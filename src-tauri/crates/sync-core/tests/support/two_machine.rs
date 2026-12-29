//! Two-machine convergence harness (plan 03-03, SYNC-01/05, D-14/D-15).
//!
//! `TwoMachine` wires two independent [`TempVault`]s to one shared transport. For the custom
//! backend (SYNC-01) it spins the real 03-09 axum sync-server on an ephemeral localhost port and
//! binds a [`SyncEngine`] per machine to a [`CustomBackendProvider`] (03-11) pointing at it; both
//! machines authenticate as the SAME built-in account (created once). The git mode (SYNC-05) lands
//! in 03-14 and still `unimplemented!()`s.
//!
//! `assert_tree_equal()` is the byte-exact blake3 oracle (D-14). `run_to_quiescence()` drives both
//! engines' change-detect + push + pull to a fixed point, bounded by [`MAX_ROUNDS`] so a self-
//! trigger loop can never hang the suite (03-RESEARCH Pattern 4): a sync-applied write records its
//! blake3 as the `synced_hash` base, so the next `detect_local_changes` sees `on_disk ==
//! synced_hash` and does NOT re-fire it as a fresh edit.
//!
//! WHY the harness drives the engine's sub-operations instead of calling `sync_once`: the engine's
//! (03-08) `push_blob` signature carries no client path and its `reconcile_remote` requires a
//! pre-existing manifest entry for a remote `file_id` (engine.rs returns `Storage` otherwise). A
//! brand-new remote file therefore needs its path (carried in `meta`, D-06) seeded into the peer's
//! manifest before reconcile. The harness does exactly that around the engine's own hardened apply
//! path (`reconcile_remote` -> `apply_remote`: atomic_write + WriteLog, no second writer), without
//! touching engine.rs (owned by 03-08/03-13).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sync_core::{
    CustomBackendProvider, FileId, GitCredentials, GitProvider, Manifest, ManifestEntry,
    ReconcileOutcome, SyncCursor, SyncEngine, SyncError, SyncProvider, TokenProvider, VersionVector,
};
use vault_fs::{VaultRoot, WriteLog};

use super::temp_vault::TempVault;

/// The extra, path-bearing surface the drive loop needs on top of [`SyncProvider`]: a brand-new
/// file's client path must travel to the peer (the trait's `push_blob`/`fetch_blob` carry none). The
/// custom backend stashes it in opaque meta (D-06); the git provider's path IS the plaintext id
/// (D-11). Implementing it for BOTH lets one generic `drive_one` drive either transport uniformly.
#[async_trait::async_trait]
trait HarnessProvider: SyncProvider {
    async fn push_note(
        &self,
        id: &FileId,
        vv: &VersionVector,
        rel_path: &str,
        bytes: &[u8],
    ) -> Result<(), SyncError>;
    async fn fetch_path(&self, id: &FileId) -> Result<String, SyncError>;
}

#[async_trait::async_trait]
impl HarnessProvider for CustomBackendProvider {
    async fn push_note(
        &self,
        id: &FileId,
        vv: &VersionVector,
        rel_path: &str,
        bytes: &[u8],
    ) -> Result<(), SyncError> {
        CustomBackendProvider::push_note(self, id, vv, rel_path, bytes).await
    }
    async fn fetch_path(&self, id: &FileId) -> Result<String, SyncError> {
        CustomBackendProvider::fetch_path(self, id).await
    }
}

#[async_trait::async_trait]
impl HarnessProvider for GitProvider {
    async fn push_note(
        &self,
        id: &FileId,
        vv: &VersionVector,
        rel_path: &str,
        bytes: &[u8],
    ) -> Result<(), SyncError> {
        GitProvider::push_note(self, id, vv, rel_path, bytes).await
    }
    async fn fetch_path(&self, id: &FileId) -> Result<String, SyncError> {
        GitProvider::fetch_path(self, id).await
    }
}

/// Which transport the two machines share.
enum Mode {
    /// The custom axum backend. The `base_url` passed to `custom()` is a placeholder; the harness
    /// binds its own real `InprocServer` in `run_to_quiescence` (SYNC-01, D-15).
    Custom,
    /// A shared bare git repo both machines push/pull against (SYNC-05, plaintext paths — D-11).
    Git { bare_repo: PathBuf },
}

/// Bounds `run_to_quiescence()` so a self-triggering change loop can never hang the suite (Pattern 4).
pub const MAX_ROUNDS: usize = 32;

/// Lazily-built custom-backend state: the running server + one engine per machine. Held across
/// `run_to_quiescence` calls so a second round (e.g. `no_self_trigger_loop`) reuses the same
/// account, manifests, and sync bases.
struct CustomState {
    engines: [SyncEngine<CustomBackendProvider>; 2],
    _server_task: tokio::task::JoinHandle<()>,
    _store_dir: tempfile::TempDir,
}

/// Lazily-built git-backend state: one engine per machine, each bound to its OWN local clone of the
/// shared bare repo (SYNC-05, D-11). The clone dirs are held so they outlive the engines.
struct GitState {
    engines: [SyncEngine<GitProvider>; 2],
    _clone_dirs: [tempfile::TempDir; 2],
}

/// Two machines + one shared transport; the convergence oracle for SYNC-01/05.
pub struct TwoMachine {
    machines: [TempVault; 2],
    mode: Mode,
    custom: Option<CustomState>,
    git: Option<GitState>,
}

impl TwoMachine {
    /// Two fresh vaults syncing through the custom backend. The `_server_base_url` argument is a
    /// placeholder kept for the 03-03 call sites; the harness dials its own in-process server.
    pub fn custom(_server_base_url: impl Into<String>) -> Self {
        Self {
            machines: [TempVault::new(), TempVault::new()],
            mode: Mode::Custom,
            custom: None,
            git: None,
        }
    }

    /// Two fresh vaults syncing through a shared bare git repo, initialized at `bare_repo_dir`
    /// (SYNC-05). The caller owns the directory (e.g. a `tempfile::TempDir`).
    pub fn git(bare_repo_dir: impl AsRef<Path>) -> Self {
        let bare_repo = bare_repo_dir.as_ref().to_path_buf();
        git2::Repository::init_bare(&bare_repo).expect("init bare git repo");
        Self {
            machines: [TempVault::new(), TempVault::new()],
            mode: Mode::Git { bare_repo },
            custom: None,
            git: None,
        }
    }

    /// Machine 0 or 1.
    pub fn machine(&self, i: usize) -> &TempVault {
        &self.machines[i]
    }

    /// Drive both machines' change-detect + push + pull until neither produces a new change,
    /// bounded by [`MAX_ROUNDS`] (SYNC-01). Git mode lands in 03-14.
    pub async fn run_to_quiescence(&mut self) {
        match self.mode {
            Mode::Custom => self.run_custom_to_quiescence().await,
            Mode::Git { .. } => self.run_git_to_quiescence().await,
        }
    }

    async fn run_git_to_quiescence(&mut self) {
        if self.git.is_none() {
            self.git = Some(self.build_git_state());
        }
        let gs = self.git.as_ref().expect("git state built");

        for _ in 0..MAX_ROUNDS {
            let w0 = Self::drive_one(&gs.engines[0]).await;
            let w1 = Self::drive_one(&gs.engines[1]).await;
            if !w0 && !w1 {
                return;
            }
        }
        panic!("run_to_quiescence (git) did not converge within MAX_ROUNDS ({MAX_ROUNDS})");
    }

    /// Build one engine per machine, each bound to its own clone of the shared bare repo (SYNC-05).
    fn build_git_state(&self) -> GitState {
        let Mode::Git { ref bare_repo } = self.mode else {
            unreachable!("build_git_state called in non-git mode");
        };
        let remote_url = bare_repo.to_str().expect("utf-8 bare repo path").to_string();
        let clone0 = tempfile::tempdir().expect("git clone dir 0");
        let clone1 = tempfile::tempdir().expect("git clone dir 1");
        let e0 = self.build_git_engine(0, &remote_url, clone0.path());
        let e1 = self.build_git_engine(1, &remote_url, clone1.path());
        GitState { engines: [e0, e1], _clone_dirs: [clone0, clone1] }
    }

    /// One machine's git engine: a `VaultRoot` over its temp vault + an in-memory manifest + a
    /// `WriteLog` + its device id, bound to a `GitProvider` cloning the shared bare repo. The clone
    /// working tree (where git stores PLAINTEXT paths, D-11) is a SEPARATE dir, never the vault.
    fn build_git_engine(&self, i: usize, remote_url: &str, clone_dir: &Path) -> SyncEngine<GitProvider> {
        let root = VaultRoot::new(self.machines[i].path()).expect("canonical vault root");
        let manifest = Manifest::open_in_memory().expect("in-memory manifest");
        let device = self.machines[i].device().clone();
        let provider = GitProvider::new(remote_url, clone_dir, "main", GitCredentials::None)
            .expect("git provider");
        SyncEngine::new(root, manifest, WriteLog::new(), device, provider)
    }

    async fn run_custom_to_quiescence(&mut self) {
        if self.custom.is_none() {
            self.custom = Some(self.build_custom_state().await);
        }
        let cs = self.custom.as_ref().expect("custom state built");

        for _ in 0..MAX_ROUNDS {
            // Drive each machine once; a full round with no work on either side is quiescence.
            let w0 = Self::drive_one(&cs.engines[0]).await;
            let w1 = Self::drive_one(&cs.engines[1]).await;
            if !w0 && !w1 {
                return;
            }
        }
        // Reaching the cap means the loop never settled — surface it loudly (Pattern 4 regression).
        panic!("run_to_quiescence did not converge within MAX_ROUNDS ({MAX_ROUNDS}) — self-trigger loop?");
    }

    /// Build the in-process server + one engine per machine, both authenticated as one account.
    async fn build_custom_state(&self) -> CustomState {
        let store_dir = tempfile::tempdir().expect("server store dir");
        let store = Arc::new(sync_server::open_store(store_dir.path()).expect("open store"));
        let app = sync_server::router::build(store);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind 127.0.0.1:0");
        let base = format!("http://{}", listener.local_addr().expect("local addr"));
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        // One shared built-in account; both machines sync as the same user (D-09).
        let token = sync_core::create_account_and_token(&base, "lattice-mvp", "s3cret-passphrase-xyz", true)
            .await
            .expect("account + session");
        let token_provider: TokenProvider = Arc::new(move || token.clone());

        let e0 = self.build_engine(0, &base, token_provider.clone());
        let e1 = self.build_engine(1, &base, token_provider);

        CustomState { engines: [e0, e1], _server_task: server_task, _store_dir: store_dir }
    }

    /// One machine's engine: a fresh `VaultRoot` over the same temp dir, an in-memory manifest, a
    /// `WriteLog`, the machine's stable device id, and a provider dialing the shared server.
    fn build_engine(&self, i: usize, base: &str, token: TokenProvider) -> SyncEngine<CustomBackendProvider> {
        let root = VaultRoot::new(self.machines[i].path()).expect("canonical vault root");
        let manifest = Manifest::open_in_memory().expect("in-memory manifest");
        let device = self.machines[i].device().clone();
        let provider = CustomBackendProvider::new(base, token, true).expect("provider");
        SyncEngine::new(root, manifest, WriteLog::new(), device, provider)
    }

    /// Push this machine's local edits (path-bearing) then pull + reconcile remote changes, seeding
    /// a brand-new remote file's path into the manifest first (D-06). Returns whether any work was
    /// done — a false on both machines in one round means quiescence.
    async fn drive_one<P: HarnessProvider>(engine: &SyncEngine<P>) -> bool {
        let mut did_work = false;

        // --- push: detect local edits and ship each with its client path as opaque meta ---------
        let locals = engine.detect_local_changes().expect("detect_local_changes");
        for lc in &locals {
            engine
                .provider()
                .push_note(&lc.file_id, &lc.vv, &lc.rel_path, &lc.bytes)
                .await
                .expect("push_note");
            // The pushed bytes are now the synced base → next scan won't re-detect them (Pattern 4).
            engine.manifest().set_synced_hash(&lc.file_id, &lc.content_hash).expect("set_synced_hash");
            did_work = true;
        }

        // --- pull: reconcile each advertised change through the engine's hardened apply path ------
        let changes = engine.provider().changes_since(&SyncCursor::default()).await.expect("changes_since");
        for ch in &changes {
            // A brand-new remote file_id needs its path seeded before reconcile (engine requires a
            // manifest entry to know where to apply; the path lives in meta, D-06).
            if engine.manifest().by_file_id(&ch.file_id).expect("by_file_id").is_none() {
                let rel = engine.provider().fetch_path(&ch.file_id).await.expect("fetch_path");
                // Same path under a DIFFERENT file_id = a concurrent *create* (both machines made the
                // note independently, D-06). Resolving this by seeding `rel` would collide on the
                // manifest's unique-path index, so 03-13 hands it to the engine's lossless conflict
                // path: the primary is never overwritten, the remote bytes become a byte-exact
                // `*.conflict` sibling, and the remote file_id is registered AT the copy path so it
                // reconciles as an ordinary distinct file and never re-conflicts (D-14, Pitfall 3).
                if engine.manifest().by_path(&rel).expect("by_path").is_some() {
                    if engine
                        .resolve_concurrent_create(&ch.file_id, &ch.vv, &rel)
                        .await
                        .expect("resolve_concurrent_create")
                        .is_some()
                    {
                        did_work = true;
                    }
                    continue;
                }
                engine
                    .manifest()
                    .upsert(&ManifestEntry {
                        file_id: ch.file_id.clone(),
                        rel_path: rel,
                        vv: VersionVector::new(),
                        content_hash: None,
                        synced_hash: None,
                        deleted: ch.deleted,
                    })
                    .expect("seed remote path");
            }
            match engine.reconcile_remote(ch).await.expect("reconcile_remote") {
                ReconcileOutcome::FastForwarded { .. } | ReconcileOutcome::Pushed { .. } => {
                    did_work = true;
                }
                ReconcileOutcome::Skip | ReconcileOutcome::Conflict { .. } => {}
            }
        }

        did_work
    }

    /// Panic unless both vaults hold byte-identical trees (D-14 lossless convergence). Real now.
    pub fn assert_tree_equal(&self) {
        let a = self.machines[0].tree_hashes();
        let b = self.machines[1].tree_hashes();
        assert_eq!(
            a, b,
            "vault trees diverged:\n  machine 0: {a:#?}\n  machine 1: {b:#?}"
        );
    }
}
