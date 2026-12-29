//! The `GitProvider` — the ALTERNATIVE [`SyncProvider`] (D-15), syncing a vault through a git remote
//! over `git2` 0.21 (clone/fetch/commit/push against a bare remote). Selected via the provider
//! factory when a user prefers their own private git host instead of the custom backend (SYNC-05).
//!
//! # DOCUMENTED LIMITATION (D-11): git syncs PLAINTEXT paths AND content
//!
//! The git provider records vault file **paths** and **content** in the remote **as plaintext** —
//! this is git's native model and the whole reason git is useful (real diffs/history). The E2E
//! path+content encryption of the custom backend (D-06) therefore **does NOT apply to the git
//! provider**: anyone with access to the git remote sees the real tree. This is the owner-accepted,
//! surfaced trade-off (D-11) — the opaque-blob-in-git alternative was rejected because it destroys
//! git's value. If you need E2E, use the custom backend; git is the plaintext convenience option.
//! Consequently the file identity used on the wire here is the **vault-relative path itself**, not an
//! opaque [`FileId`] — git has no place to carry a side-channel id, and plaintext paths are already
//! accepted (D-11).
//!
//! # Reuse (no second writer)
//!
//! Incoming changes are applied to the vault by the sync-core engine through its hardened
//! `apply_remote` path (`atomic_write` + `WriteLog`, path-validated — D-01); this provider NEVER
//! writes into the vault directory. Its own git working tree is a SEPARATE local clone, and the
//! per-path version-vector bookkeeping it needs (git has no native VV) rides in a dotfile sidecar
//! (`.lattice-meta.json`) inside that clone — never in the vault, so the convergence oracle (which
//! skips dotfiles) and the user's vault stay clean.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use async_trait::async_trait;
use git2::build::CheckoutBuilder;
use git2::{
    Cred, FetchOptions, IndexAddOption, PushOptions, RemoteCallbacks, Repository, ResetType,
    Signature, Tree, TreeWalkMode, TreeWalkResult,
};

use crate::error::SyncError;
use crate::provider::{RemoteChange, SyncCursor, SyncProvider};
use crate::types::FileId;
use crate::vv::VersionVector;

/// Sidecar file (a dotfile, so the vault/convergence walkers skip it) carrying the per-path version
/// vectors git cannot represent natively. Lives ONLY in the provider's local clone, never the vault.
const META_FILE: &str = ".lattice-meta.json";

/// Bounds push retries on a non-fast-forward rejection (a peer pushed between our fetch and push).
const PUSH_RETRIES: usize = 8;

/// `rel_path -> version vector`. The provider's git-native substitute for the custom backend's
/// per-object `vv_summary`.
type MetaMap = BTreeMap<String, VersionVector>;

/// Credential source for the git remote. Local filesystem / public remotes need none (the
/// two-machine harness); HTTPS/token auth is injected from the keychain by the Tauri layer (03-16,
/// D-13) — never baked into config, keeping config secret-free (D-15).
pub enum GitCredentials {
    /// Local path or otherwise anonymous remote — no auth (the convergence harness).
    None,
    /// HTTPS basic / token auth: username + injected secret.
    UserPass { username: String, secret: String },
}

/// The alternative sync transport: a local git clone bound to a bare remote. Blobs crossing this
/// provider are PLAINTEXT by design (D-11). `git2::Repository` is `Send` but not `Sync`, so it is
/// guarded by a `Mutex` (no `.await` is ever held across the guard — all git work is synchronous).
pub struct GitProvider {
    repo: Mutex<Repository>,
    branch: String,
    creds: GitCredentials,
}

impl GitProvider {
    /// Build a provider for `remote_url` (a bare remote — a filesystem path or a git URL), cloning
    /// into `workdir`, tracking `branch`, authenticating via `creds`. Lazy: this only initializes the
    /// local repo + wires the remote; no network/fetch happens until the first sync method is called.
    pub fn new(
        remote_url: impl Into<String>,
        workdir: impl AsRef<Path>,
        branch: impl Into<String>,
        creds: GitCredentials,
    ) -> Result<Self, SyncError> {
        let remote_url = remote_url.into();
        let branch = branch.into();
        let workdir = workdir.as_ref();
        std::fs::create_dir_all(workdir).map_err(|_| SyncError::Storage)?;

        // Init (or reopen) a normal repo with a working tree at `workdir`.
        let repo = Repository::init(workdir).map_err(|_| SyncError::Transport)?;

        // Wire (or re-point) the "origin" remote at the bare repo.
        if repo.find_remote("origin").is_err() {
            repo.remote("origin", &remote_url).map_err(|_| SyncError::Transport)?;
        } else {
            repo.remote_set_url("origin", &remote_url).map_err(|_| SyncError::Transport)?;
        }

        // Point HEAD at our branch so the first commit is born there (deterministic branch name,
        // independent of the host's init.defaultBranch).
        let branch_ref = format!("refs/heads/{branch}");
        repo.set_head(&branch_ref).map_err(|_| SyncError::Transport)?;

        Ok(Self { repo: Mutex::new(repo), branch, creds })
    }

    fn branch_ref(&self) -> String {
        format!("refs/heads/{}", self.branch)
    }

    fn tracking_ref(&self) -> String {
        format!("refs/remotes/origin/{}", self.branch)
    }

    /// Remote callbacks carrying credentials (only exercised for authenticated remotes; local/path
    /// transports never invoke the credentials callback).
    fn remote_callbacks(&self) -> RemoteCallbacks<'_> {
        let creds = &self.creds;
        let mut cb = RemoteCallbacks::new();
        cb.credentials(move |_url, username_from_url, _allowed| match creds {
            GitCredentials::UserPass { username, secret } => {
                Cred::userpass_plaintext(username, secret)
            }
            GitCredentials::None => Cred::username(username_from_url.unwrap_or("git")),
        });
        cb
    }

    /// Fetch every head from the remote into `refs/remotes/origin/*`. A wildcard refspec tolerates an
    /// empty remote (no specific ref to resolve) without erroring.
    fn fetch(&self, repo: &Repository) -> Result<(), SyncError> {
        let mut remote = repo.find_remote("origin").map_err(|_| SyncError::Transport)?;
        let mut fo = FetchOptions::new();
        fo.remote_callbacks(self.remote_callbacks());
        remote
            .fetch(&["+refs/heads/*:refs/remotes/origin/*"], Some(&mut fo), None)
            .map_err(|_| SyncError::Transport)
    }

    /// Push our branch to the bare remote.
    fn push(&self, repo: &Repository) -> Result<(), SyncError> {
        let mut remote = repo.find_remote("origin").map_err(|_| SyncError::Transport)?;
        let mut po = PushOptions::new();
        po.remote_callbacks(self.remote_callbacks());
        let refspec = format!("{0}:{0}", self.branch_ref());
        remote.push(&[&refspec], Some(&mut po)).map_err(|_| SyncError::Transport)
    }

    /// The tree at the remote tip (`None` when the remote has no commits yet). Fetches first.
    fn remote_tip_tree<'r>(&self, repo: &'r Repository) -> Result<Option<Tree<'r>>, SyncError> {
        self.fetch(repo)?;
        match repo.refname_to_id(&self.tracking_ref()) {
            Ok(oid) => {
                let commit = repo.find_commit(oid).map_err(|_| SyncError::Transport)?;
                Ok(Some(commit.tree().map_err(|_| SyncError::Transport)?))
            }
            Err(_) => Ok(None),
        }
    }

    /// Reset the local working tree + branch to the remote tip (so a new commit parents off it). A
    /// no-op against an empty remote (we then make the initial commit on an unborn branch).
    fn checkout_remote_tip(&self, repo: &Repository) -> Result<(), SyncError> {
        self.fetch(repo)?;
        if let Ok(oid) = repo.refname_to_id(&self.tracking_ref()) {
            let commit = repo.find_commit(oid).map_err(|_| SyncError::Transport)?;
            repo.reference(&self.branch_ref(), oid, true, "sync: fast-forward to remote tip")
                .map_err(|_| SyncError::Transport)?;
            repo.set_head(&self.branch_ref()).map_err(|_| SyncError::Transport)?;
            let mut co = CheckoutBuilder::new();
            co.force();
            repo.reset(commit.as_object(), ResetType::Hard, Some(&mut co))
                .map_err(|_| SyncError::Transport)?;
        }
        Ok(())
    }

    /// Stage the whole working tree (adds + modifications + deletions), commit on top of the current
    /// branch tip, and push. Retries from a fresh remote tip on a non-fast-forward rejection.
    ///
    /// `mutate` receives the clone's working directory and the current meta map; it edits files and
    /// updates the version vectors, and the sidecar is persisted + committed alongside the content.
    fn commit_and_push<F>(&self, message: &str, mutate: F) -> Result<(), SyncError>
    where
        F: Fn(&Path, &mut MetaMap) -> Result<(), SyncError>,
    {
        let repo = self.repo.lock().map_err(|_| SyncError::Storage)?;
        let mut last_err = SyncError::Transport;

        for _ in 0..PUSH_RETRIES {
            // Start each attempt from the authoritative remote tip.
            self.checkout_remote_tip(&repo)?;
            let workdir = repo.workdir().ok_or(SyncError::Storage)?.to_path_buf();

            // Apply the caller's change to content + the sidecar, then persist the sidecar.
            let mut meta = read_meta_from_disk(&workdir)?;
            mutate(&workdir, &mut meta)?;
            write_meta_to_disk(&workdir, &meta)?;

            // Stage everything (add_all catches new/modified; update_all catches deletions).
            let mut index = repo.index().map_err(|_| SyncError::Storage)?;
            index
                .add_all(["*"].iter(), IndexAddOption::DEFAULT, None)
                .map_err(|_| SyncError::Storage)?;
            index.update_all(["*"].iter(), None).map_err(|_| SyncError::Storage)?;
            index.write().map_err(|_| SyncError::Storage)?;
            let tree_oid = index.write_tree().map_err(|_| SyncError::Storage)?;
            let tree = repo.find_tree(tree_oid).map_err(|_| SyncError::Storage)?;

            let sig = Signature::now("Lattice Sync", "sync@lattice.local")
                .map_err(|_| SyncError::Storage)?;
            let parent = repo
                .refname_to_id(&self.branch_ref())
                .ok()
                .and_then(|oid| repo.find_commit(oid).ok());
            let parents: Vec<&git2::Commit> = parent.iter().collect();
            repo.commit(Some(&self.branch_ref()), &sig, &sig, message, &tree, &parents)
                .map_err(|_| SyncError::Storage)?;

            match self.push(&repo) {
                Ok(()) => return Ok(()),
                // A peer pushed in between → re-fetch the new tip and rebuild the commit.
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }
}

// Read a blob's bytes at `rel` from `tree` (plaintext — D-11).
fn blob_at(repo: &Repository, tree: &Tree, rel: &str) -> Result<Vec<u8>, SyncError> {
    let entry = tree.get_path(Path::new(rel)).map_err(|_| SyncError::Transport)?;
    let obj = entry.to_object(repo).map_err(|_| SyncError::Transport)?;
    let blob = obj.as_blob().ok_or(SyncError::Transport)?;
    Ok(blob.content().to_vec())
}

// Read the version-vector sidecar from a committed tree (empty map when absent).
fn read_meta_from_tree(repo: &Repository, tree: &Tree) -> Result<MetaMap, SyncError> {
    match tree.get_path(Path::new(META_FILE)) {
        Ok(entry) => {
            let obj = entry.to_object(repo).map_err(|_| SyncError::Transport)?;
            let blob = obj.as_blob().ok_or(SyncError::Transport)?;
            Ok(serde_json::from_slice(blob.content())?)
        }
        Err(_) => Ok(MetaMap::new()),
    }
}

fn read_meta_from_disk(workdir: &Path) -> Result<MetaMap, SyncError> {
    match std::fs::read(workdir.join(META_FILE)) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(_) => Ok(MetaMap::new()),
    }
}

fn write_meta_to_disk(workdir: &Path, meta: &MetaMap) -> Result<(), SyncError> {
    let bytes = serde_json::to_vec(meta)?;
    std::fs::write(workdir.join(META_FILE), bytes).map_err(|_| SyncError::Storage)
}

// Every plaintext note path in the tree (dotfiles — including the sidecar — skipped), in tree order.
fn note_paths(tree: &Tree) -> Vec<String> {
    let mut paths = Vec::new();
    let _ = tree.walk(TreeWalkMode::PreOrder, |root, entry| {
        if entry.kind() == Some(git2::ObjectType::Blob) {
            if let Ok(name) = std::str::from_utf8(entry.name_bytes()) {
                // Skip dotfiles anywhere in the path (the sidecar, and any `.`-prefixed dir).
                if !name.starts_with('.') && !root.split('/').any(|c| c.starts_with('.')) {
                    paths.push(format!("{root}{name}"));
                }
            }
        }
        TreeWalkResult::Ok
    });
    paths
}

#[async_trait]
impl SyncProvider for GitProvider {
    /// Every note at the remote tip as a plaintext-path change carrying its sidecar version vector.
    /// The `cursor` is ignored: like the custom provider's "from the beginning" scan, the engine's
    /// version-vector dominance makes re-advertising already-applied files idempotent (Equal → Skip).
    async fn changes_since(&self, _cursor: &SyncCursor) -> Result<Vec<RemoteChange>, SyncError> {
        let repo = self.repo.lock().map_err(|_| SyncError::Storage)?;
        let tree = match self.remote_tip_tree(&repo)? {
            Some(t) => t,
            None => return Ok(Vec::new()),
        };
        let meta = read_meta_from_tree(&repo, &tree)?;

        let mut out = Vec::new();
        for rel in note_paths(&tree) {
            let bytes = blob_at(&repo, &tree, &rel)?;
            let vv = meta.get(&rel).cloned().unwrap_or_default();
            // D-11: the file identity on the git wire IS the plaintext path (no opaque id exists).
            out.push(RemoteChange {
                file_id: FileId::new(rel),
                vv,
                size: bytes.len() as u64,
                deleted: false,
            });
        }
        Ok(out)
    }

    /// Fetch a note's plaintext bytes at the remote tip. `id` is the vault-relative path (D-11).
    async fn fetch_blob(&self, id: &FileId) -> Result<Vec<u8>, SyncError> {
        let repo = self.repo.lock().map_err(|_| SyncError::Storage)?;
        let tree = self.remote_tip_tree(&repo)?.ok_or(SyncError::Transport)?;
        blob_at(&repo, &tree, id.as_str())
    }

    /// Push `bytes` for the path `id` (D-11) carrying its version vector. Trait-level push: the id IS
    /// the path, so content and sidecar both key on it.
    async fn push_blob(&self, id: &FileId, vv: &VersionVector, bytes: &[u8]) -> Result<(), SyncError> {
        let rel = id.as_str().to_string();
        let vv = vv.clone();
        let bytes = bytes.to_vec();
        self.commit_and_push(&format!("sync: update {rel}"), move |workdir, meta| {
            write_note_file(workdir, &rel, &bytes)?;
            meta.insert(rel.clone(), vv.clone());
            Ok(())
        })
    }

    /// Tombstone `id` (a path, D-11): remove the file + its sidecar entry, commit, push.
    async fn delete(&self, id: &FileId, _vv: &VersionVector) -> Result<(), SyncError> {
        let rel = id.as_str().to_string();
        self.commit_and_push(&format!("sync: delete {rel}"), move |workdir, meta| {
            let abs = workdir.join(&rel);
            if abs.exists() {
                std::fs::remove_file(&abs).map_err(|_| SyncError::Storage)?;
            }
            meta.remove(&rel);
            Ok(())
        })
    }
}

impl GitProvider {
    /// Push `bytes` for a brand-new or edited note at its client-side `rel_path` (the path-bearing
    /// counterpart to the trait's [`SyncProvider::push_blob`], used by the two-machine harness/engine
    /// when a fresh file's location must travel). Under git the path is already plaintext (D-11), so
    /// `rel_path` is authoritative and `_id` (an engine-local opaque id) is unused on the wire.
    pub async fn push_note(
        &self,
        _id: &FileId,
        vv: &VersionVector,
        rel_path: &str,
        bytes: &[u8],
    ) -> Result<(), SyncError> {
        let rel = rel_path.to_string();
        let vv = vv.clone();
        let bytes = bytes.to_vec();
        self.commit_and_push(&format!("sync: write {rel}"), move |workdir, meta| {
            write_note_file(workdir, &rel, &bytes)?;
            meta.insert(rel.clone(), vv.clone());
            Ok(())
        })
    }

    /// Resolve the client-side path a git object lives at. For git the `FileId` already IS the
    /// plaintext path (D-11), so this is the identity — kept for symmetry with the custom provider's
    /// meta-decode so the shared harness loop drives both transports uniformly.
    pub async fn fetch_path(&self, id: &FileId) -> Result<String, SyncError> {
        Ok(id.as_str().to_string())
    }
}

/// Write `bytes` to `rel` under the clone working directory, creating parent dirs. This is the
/// provider's OWN git working tree — never the vault (the vault is written only by the engine's
/// hardened `apply_remote`, D-01).
fn write_note_file(workdir: &Path, rel: &str, bytes: &[u8]) -> Result<(), SyncError> {
    let abs = workdir.join(rel);
    if let Some(parent) = abs.parent() {
        std::fs::create_dir_all(parent).map_err(|_| SyncError::Storage)?;
    }
    std::fs::write(&abs, bytes).map_err(|_| SyncError::Storage)
}

/// Helper used by the factory to pick a deterministic local clone directory for a git remote when
/// the caller does not supply one. The Tauri layer (03-16) overrides this with the app data dir.
pub(crate) fn default_clone_dir(remote_url: &str) -> PathBuf {
    let digest = blake3::hash(remote_url.as_bytes()).to_hex().to_string();
    std::env::temp_dir().join("lattice-git-clones").join(digest)
}
