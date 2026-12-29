//! The `SyncEngine` core — blake3 change-detection against a `synced_hash` base, version-vector
//! merge, and the fast-forward apply step (D-01/D-14, 03-RESEARCH Pattern 2 + Pattern 4).
//!
//! This plan (03-08) implements the identical / dominating / dominated cases only. A *concurrent*
//! edit is SURFACED as a conflict marker and NEVER resolved here: the lossless conflict copy is a
//! later layer (03-13). The engine is provider-agnostic — it is generic over [`SyncProvider`] so
//! nothing is hardcoded-endpoint-only (the custom provider is 03-11, git is 03-14).
//!
//! Loop safety (Pattern 4): a sync-applied write sets the file's `synced_hash` to the applied blake3
//! hash and is recorded in the `WriteLog`; a subsequent `detect_local_changes` sees `on_disk ==
//! synced_hash` and does NOT re-interpret it as a fresh local edit — so no push/echo loop forms.

use std::collections::BTreeMap;
use std::path::Path;

use crate::apply::{apply_remote, content_hash_hex};
use crate::conflict::{now_timestamp, write_conflict_copy};
use crate::error::SyncError;
use crate::manifest::{Manifest, ManifestEntry};
use crate::naming::device_short;
use crate::provider::{RemoteChange, SyncCursor, SyncProvider};
use crate::types::{ContentHash, DeviceId, FileId};
use crate::vv::{VersionVector, VvOrder};
use vault_fs::{VaultRoot, WriteLog};

/// A genuine local edit detected by change-detection, pending a push.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalChange {
    pub file_id: FileId,
    pub rel_path: String,
    pub vv: VersionVector,
    /// blake3 hex of the current on-disk bytes.
    pub content_hash: String,
    pub bytes: Vec<u8>,
}

/// What reconciling one remote change did. `Conflict` is a marker only — the conflict copy is 03-13.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReconcileOutcome {
    /// Version vectors equal — nothing to do.
    Skip,
    /// Remote dominated local — remote bytes were fast-forwarded onto disk (returns the applied hash).
    FastForwarded { file_id: FileId, applied_hash: String },
    /// Local dominated remote — local bytes were pushed to the provider.
    Pushed { file_id: FileId },
    /// Concurrent edit — resolved LOSSLESSLY (03-13, D-14): the remote bytes were written to a
    /// byte-exact `*.conflict` sibling and the primary was left untouched (never overwritten). Carries
    /// the conflict copy's vault-relative path for the webview `ConflictEntry`/`SyncEvent::Conflict`.
    Conflict { file_id: FileId, conflict_path: String },
}

/// One bounded sync pass: how many locals were pushed + the per-remote outcomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncStep {
    pub pushed: usize,
    pub outcomes: Vec<ReconcileOutcome>,
}

/// The engine: a vault root + its app-private manifest + the write-echo log + this device id, bound
/// to one transport (`provider`). Generic over the provider so the engine is not hardcoded to a
/// backend (D-15).
pub struct SyncEngine<P: SyncProvider> {
    root: VaultRoot,
    manifest: Manifest,
    write_log: WriteLog,
    device_id: DeviceId,
    provider: P,
}

impl<P: SyncProvider> SyncEngine<P> {
    pub fn new(
        root: VaultRoot,
        manifest: Manifest,
        write_log: WriteLog,
        device_id: DeviceId,
        provider: P,
    ) -> Self {
        Self { root, manifest, write_log, device_id, provider }
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn provider(&self) -> &P {
        &self.provider
    }

    /// Crate-internal: the validated vault root. Exposed so the E2E layer (`e2e_sync`, 03-15) can
    /// reuse the engine's hardened atomic apply (`apply_remote`) on decrypted bytes — there is no
    /// second write path.
    pub(crate) fn root(&self) -> &VaultRoot {
        &self.root
    }

    /// Crate-internal: the write-echo log, so an E2E-applied write is recorded exactly like the
    /// plaintext apply path and the watcher drops the echo (D-01, Pattern 4).
    pub(crate) fn write_log(&self) -> &WriteLog {
        &self.write_log
    }

    /// Crate-internal: this engine's device id (the version-vector key), for E2E conflict naming.
    pub(crate) fn device_id(&self) -> &DeviceId {
        &self.device_id
    }

    /// Scan the vault; return the files whose bytes differ from their `synced_hash` base — the
    /// genuine local edits. A file whose on-disk hash EQUALS `synced_hash` is a prior sync-apply and
    /// is NOT a change (Pattern 4, closes the self-trigger loop). First observation of new bytes
    /// bumps this device's counter exactly once (idempotent across repeated scans).
    pub fn detect_local_changes(&self) -> Result<Vec<LocalChange>, SyncError> {
        let mut out = Vec::new();
        for (rel, bytes) in self.walk_vault()? {
            let on_disk = content_hash_hex(&bytes);
            match self.manifest.by_path(&rel)? {
                Some(entry) => {
                    // Echo of our own sync-apply — the synced base — never a fresh edit.
                    if entry.synced_hash.as_ref().map(ContentHash::as_str) == Some(on_disk.as_str()) {
                        continue;
                    }
                    let mut vv = entry.vv.clone();
                    // Only bump when the bytes are NEWLY observed, so re-scanning a not-yet-pushed
                    // edit does not double-bump the counter.
                    let newly_observed =
                        entry.content_hash.as_ref().map(ContentHash::as_str) != Some(on_disk.as_str());
                    if newly_observed {
                        vv.bump(&self.device_id);
                        self.manifest.upsert(&ManifestEntry {
                            vv: vv.clone(),
                            content_hash: Some(ContentHash::new(on_disk.clone())),
                            ..entry.clone()
                        })?;
                    }
                    out.push(LocalChange {
                        file_id: entry.file_id,
                        rel_path: rel,
                        vv,
                        content_hash: on_disk,
                        bytes,
                    });
                }
                None => {
                    // A brand-new local file: fresh opaque file_id, this device's counter at 1.
                    let file_id = FileId::generate();
                    let mut vv = VersionVector::new();
                    vv.bump(&self.device_id);
                    self.manifest.upsert(&ManifestEntry {
                        file_id: file_id.clone(),
                        rel_path: rel.clone(),
                        vv: vv.clone(),
                        content_hash: Some(ContentHash::new(on_disk.clone())),
                        synced_hash: None,
                        deleted: false,
                    })?;
                    out.push(LocalChange { file_id, rel_path: rel, vv, content_hash: on_disk, bytes });
                }
            }
        }
        Ok(out)
    }

    /// Reconcile ONE remote change against local state (Pattern 2 dominance):
    /// - `Equal` → skip; `Dominates` (local newer) → push; `DominatedBy` (remote newer) →
    ///   fast-forward apply + merge VV + set `synced_hash`; `Concurrent` (neither dominates) →
    ///   LOSSLESS conflict copy (D-14, SYNC-02): write the remote bytes to a byte-exact `*.conflict`
    ///   sibling via `vault-fs`, NEVER touch the primary, merge the VVs on the primary file_id, and
    ///   register the copy as a fresh terminal distinct file so it never re-conflicts (Pitfall 3).
    pub async fn reconcile_remote(&self, change: &RemoteChange) -> Result<ReconcileOutcome, SyncError> {
        let local = self.manifest.by_file_id(&change.file_id)?;
        let local_vv = local.as_ref().map(|e| e.vv.clone()).unwrap_or_default();

        match local_vv.compare(&change.vv) {
            VvOrder::Equal => Ok(ReconcileOutcome::Skip),

            VvOrder::Dominates => {
                // Local is strictly newer → push our bytes. The path source is the manifest (D-06).
                let entry = local.ok_or(SyncError::Storage)?;
                let bytes = self.read_local(&entry.rel_path)?;
                self.provider.push_blob(&change.file_id, &entry.vv, &bytes).await?;
                // The pushed bytes are now the synced base → next scan won't re-detect them.
                self.manifest.set_synced_hash(&change.file_id, &content_hash_hex(&bytes))?;
                Ok(ReconcileOutcome::Pushed { file_id: change.file_id.clone() })
            }

            VvOrder::DominatedBy => {
                // Remote is strictly newer → fast-forward it onto disk through the hardened,
                // path-validated atomic apply (D-01). The path comes from the local manifest; wiring
                // a brand-new remote file's path from its encrypted meta is 03-11/03-15.
                let entry = local.ok_or(SyncError::Storage)?;
                let bytes = self.provider.fetch_blob(&change.file_id).await?;
                let applied_hash = apply_remote(&self.root, &self.write_log, &entry.rel_path, &bytes)?;
                // Merge the remote VV into ours and record the applied bytes as the synced base.
                let mut vv = entry.vv.clone();
                vv.merge(&change.vv);
                self.manifest.upsert(&ManifestEntry {
                    vv,
                    content_hash: Some(ContentHash::new(applied_hash.clone())),
                    synced_hash: Some(ContentHash::new(applied_hash.clone())),
                    ..entry
                })?;
                Ok(ReconcileOutcome::FastForwarded { file_id: change.file_id.clone(), applied_hash })
            }

            VvOrder::Concurrent => {
                // Neither dominates → a genuine concurrent edit. Resolve LOSSLESSLY (D-14, SYNC-02):
                // the primary keeps its own bytes (never opened for write under default features); the
                // REMOTE bytes are preserved in a byte-exact `*.conflict` sibling via the shared
                // vault-fs apply path. Then merge the VVs on the primary file_id so this concurrency is
                // not re-flagged, and register the copy as a fresh terminal distinct file (Pitfall 3).
                let entry = local.ok_or(SyncError::Storage)?;
                let remote_bytes = self.provider.fetch_blob(&change.file_id).await?;
                let dev = device_short(
                    change
                        .vv
                        .leading_device(&entry.vv)
                        .as_ref()
                        .map(DeviceId::as_str)
                        .unwrap_or_else(|| self.device_id.as_str()),
                );
                let conflict_rel = write_conflict_copy(
                    &self.root,
                    &self.write_log,
                    &entry.rel_path,
                    &remote_bytes,
                    &dev,
                    &now_timestamp(),
                )?;
                let applied = content_hash_hex(&remote_bytes);

                if conflict_rel == entry.rel_path {
                    // Negative control (`neg_sync_last_writer_wins`): the primary itself was clobbered
                    // (LWW). Record the applied bytes on the primary entry so the run still terminates
                    // — the lost local edit is exactly what `conflict_never_overwrites` must catch.
                    let mut vv = entry.vv.clone();
                    vv.merge(&change.vv);
                    self.manifest.upsert(&ManifestEntry {
                        vv,
                        content_hash: Some(ContentHash::new(applied.clone())),
                        synced_hash: Some(ContentHash::new(applied)),
                        ..entry
                    })?;
                } else {
                    // Default lossless path: primary untouched. Merge the remote VV onto the primary so
                    // the same concurrency is not re-detected, then register the conflict copy under a
                    // fresh file_id + fresh single-device VV (a distinct file that syncs normally and
                    // whose unique terminal name can never re-conflict — Pitfall 3).
                    let mut vv = entry.vv.clone();
                    vv.merge(&change.vv);
                    self.manifest.upsert(&ManifestEntry { vv, ..entry.clone() })?;

                    let mut copy_vv = VersionVector::new();
                    copy_vv.bump(&self.device_id);
                    self.manifest.upsert(&ManifestEntry {
                        file_id: FileId::generate(),
                        rel_path: conflict_rel.clone(),
                        vv: copy_vv,
                        content_hash: Some(ContentHash::new(applied.clone())),
                        synced_hash: Some(ContentHash::new(applied)),
                        deleted: false,
                    })?;
                }
                Ok(ReconcileOutcome::Conflict {
                    file_id: change.file_id.clone(),
                    conflict_path: conflict_rel,
                })
            }
        }
    }

    /// Resolve a concurrent *create* — a remote `file_id` whose client path already belongs to a
    /// DIFFERENT local `file_id` (two machines independently created the same note, D-06). The engine
    /// keys dominance by `file_id`, so this path collision is detected by the caller (the sync loop,
    /// which owns the manifest's unique-path index) and handed here.
    ///
    /// LOSSLESS resolution (D-14, SYNC-02), reusing the SAME writer as `reconcile_remote`'s Concurrent
    /// arm (no second write path):
    /// - if the remote bytes are byte-identical to the local primary, it is NOT a conflict (a
    ///   duplicate create of identical content) → `Ok(None)`, nothing written;
    /// - otherwise write the remote bytes to a byte-exact `*.conflict` sibling (primary untouched) and
    ///   register `remote_id` at that copy path carrying the remote VV, so it reconciles as an ordinary
    ///   distinct file and never re-conflicts (Pitfall 3). Returns the conflict copy's path.
    pub async fn resolve_concurrent_create(
        &self,
        remote_id: &FileId,
        remote_vv: &VersionVector,
        primary_rel: &str,
    ) -> Result<Option<String>, SyncError> {
        let remote_bytes = self.provider.fetch_blob(remote_id).await?;
        let local_bytes = self.read_local(primary_rel)?;
        if remote_bytes == local_bytes {
            // Identical content under two file_ids → de-dup, not a conflict. Nothing to write.
            return Ok(None);
        }

        let dev = device_short(
            remote_vv
                .devices()
                .into_iter()
                .next_back()
                .as_ref()
                .map(DeviceId::as_str)
                .unwrap_or_else(|| self.device_id.as_str()),
        );
        let conflict_rel = write_conflict_copy(
            &self.root,
            &self.write_log,
            primary_rel,
            &remote_bytes,
            &dev,
            &now_timestamp(),
        )?;
        let applied = content_hash_hex(&remote_bytes);

        if conflict_rel == primary_rel {
            // Negative control (LWW): the primary was overwritten. Advance ONLY the EXISTING primary
            // entry's content/synced base (NOT its VV — merging would make it re-dominate and re-push,
            // flip-flopping the server) so change-detect does not re-fire and the loop terminates via
            // the identical-bytes de-dup next round. No new file_id is registered — the silently lost
            // local edit is exactly the bug `conflict_never_overwrites` must catch.
            if let Some(entry) = self.manifest.by_path(primary_rel)? {
                self.manifest.upsert(&ManifestEntry {
                    content_hash: Some(ContentHash::new(applied.clone())),
                    synced_hash: Some(ContentHash::new(applied)),
                    ..entry
                })?;
            }
        } else {
            // Default lossless path: register the remote file_id AT the conflict copy path carrying its
            // own (remote) VV + synced base. `reconcile_remote` then treats it as Equal/DominatedBy (a
            // normal distinct file), so it converges without ever re-conflicting (Pitfall 3).
            self.manifest.upsert(&ManifestEntry {
                file_id: remote_id.clone(),
                rel_path: conflict_rel.clone(),
                vv: remote_vv.clone(),
                content_hash: Some(ContentHash::new(applied.clone())),
                synced_hash: Some(ContentHash::new(applied)),
                deleted: false,
            })?;
        }
        Ok(Some(conflict_rel))
    }

    /// One bounded sync pass: detect + push local edits, then pull + reconcile remote changes. No
    /// internal loop — the harness's `run_to_quiescence` (03-11) calls this under `MAX_ROUNDS`.
    pub async fn sync_once(&self) -> Result<SyncStep, SyncError> {
        let locals = self.detect_local_changes()?;
        for lc in &locals {
            self.provider.push_blob(&lc.file_id, &lc.vv, &lc.bytes).await?;
            self.manifest.set_synced_hash(&lc.file_id, &lc.content_hash)?;
        }
        let changes = self.provider.changes_since(&SyncCursor::default()).await?;
        let mut outcomes = Vec::with_capacity(changes.len());
        for ch in &changes {
            outcomes.push(self.reconcile_remote(ch).await?);
        }
        Ok(SyncStep { pushed: locals.len(), outcomes })
    }

    fn read_local(&self, rel: &str) -> Result<Vec<u8>, SyncError> {
        std::fs::read(self.root.path().join(rel)).map_err(|_| SyncError::Storage)
    }

    /// rel-path (forward-slash) -> bytes for every non-dotfile under the vault root. Dotfiles/dirs
    /// (`.git`, vault-fs `.lattice-tmp-*`) are skipped exactly like the convergence oracle.
    fn walk_vault(&self) -> Result<Vec<(String, Vec<u8>)>, SyncError> {
        let mut out = BTreeMap::new();
        walk(self.root.path(), self.root.path(), &mut out)?;
        Ok(out.into_iter().collect())
    }
}

fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) -> Result<(), SyncError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Ok(()),
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            walk(base, &path, out)?;
        } else if path.is_file() {
            let bytes = std::fs::read(&path).map_err(|_| SyncError::Storage)?;
            let rel = path
                .strip_prefix(base)
                .map_err(|_| SyncError::Storage)?
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(rel, bytes);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use vault_fs::{atomic_write, VaultRoot};

    /// In-memory provider — exercises the engine without a real backend (03-11 binds the real one).
    #[derive(Default)]
    struct MockProvider {
        /// file_id -> bytes the provider will hand back on fetch_blob.
        blobs: Mutex<HashMap<String, Vec<u8>>>,
        /// What the engine pushed, in order.
        pushed: Mutex<Vec<(FileId, VersionVector, Vec<u8>)>>,
    }

    impl MockProvider {
        fn with_blob(id: &FileId, bytes: &[u8]) -> Self {
            let m = Self::default();
            m.blobs.lock().unwrap().insert(id.as_str().to_string(), bytes.to_vec());
            m
        }
        fn pushed(&self) -> Vec<(FileId, VersionVector, Vec<u8>)> {
            self.pushed.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl SyncProvider for MockProvider {
        async fn changes_since(&self, _c: &SyncCursor) -> Result<Vec<RemoteChange>, SyncError> {
            Ok(vec![])
        }
        async fn fetch_blob(&self, id: &FileId) -> Result<Vec<u8>, SyncError> {
            self.blobs
                .lock()
                .unwrap()
                .get(id.as_str())
                .cloned()
                .ok_or(SyncError::Transport)
        }
        async fn push_blob(&self, id: &FileId, vv: &VersionVector, bytes: &[u8]) -> Result<(), SyncError> {
            self.pushed.lock().unwrap().push((id.clone(), vv.clone(), bytes.to_vec()));
            Ok(())
        }
        async fn delete(&self, _id: &FileId, _vv: &VersionVector) -> Result<(), SyncError> {
            Ok(())
        }
    }

    fn dev() -> DeviceId {
        DeviceId::new("device-local")
    }

    fn remote_dev() -> DeviceId {
        DeviceId::new("device-remote")
    }

    fn vv_of(pairs: &[(&DeviceId, u64)]) -> VersionVector {
        let mut v = VersionVector::new();
        for (d, n) in pairs {
            v.set(d, *n);
        }
        v
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        root: VaultRoot,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = VaultRoot::new(dir.path()).unwrap();
        Fixture { _dir: dir, root }
    }

    /// Write a file directly onto disk (simulating a prior state), bypassing the engine.
    fn put_file(root: &VaultRoot, rel: &str, bytes: &[u8]) {
        let abs = root.path().join(rel);
        if let Some(p) = abs.parent() {
            std::fs::create_dir_all(p).unwrap();
        }
        atomic_write(&abs, bytes).unwrap();
    }

    #[tokio::test]
    async fn dominated_remote_fast_forwards_and_leaves_no_new_local_change() {
        let fx = fixture();
        let file_id = FileId::new("fid-note");
        let old = b"# Note\n\nold body\n";
        let new = b"# Note\n\nnew body from remote\n";

        // Local baseline: the note exists on disk with `old`, manifest VV {local:1}, synced to old.
        put_file(&fx.root, "Note.md", old);
        let manifest = Manifest::open_in_memory().unwrap();
        manifest
            .upsert(&ManifestEntry {
                file_id: file_id.clone(),
                rel_path: "Note.md".into(),
                vv: vv_of(&[(&dev(), 1)]),
                content_hash: Some(ContentHash::new(content_hash_hex(old))),
                synced_hash: Some(ContentHash::new(content_hash_hex(old))),
                deleted: false,
            })
            .unwrap();

        let provider = MockProvider::with_blob(&file_id, new);
        let engine = SyncEngine::new(fx.root, manifest, WriteLog::new(), dev(), provider);

        // Remote VV {local:1, remote:1} strictly dominates local {local:1} → fast-forward.
        let change = RemoteChange {
            file_id: file_id.clone(),
            vv: vv_of(&[(&dev(), 1), (&remote_dev(), 1)]),
            size: new.len() as u64,
            deleted: false,
        };
        let outcome = engine.reconcile_remote(&change).await.unwrap();
        assert_eq!(
            outcome,
            ReconcileOutcome::FastForwarded {
                file_id: file_id.clone(),
                applied_hash: content_hash_hex(new),
            }
        );

        // Remote bytes are on disk, byte-exact.
        assert_eq!(std::fs::read(engine.root.path().join("Note.md")).unwrap(), new);
        // synced_hash advanced to the applied bytes.
        let entry = engine.manifest().by_file_id(&file_id).unwrap().unwrap();
        assert_eq!(entry.synced_hash, Some(ContentHash::new(content_hash_hex(new))));

        // No self-trigger loop: a re-scan sees on_disk == synced_hash → nothing detected.
        assert!(engine.detect_local_changes().unwrap().is_empty());
    }

    #[tokio::test]
    async fn dominating_local_pushes() {
        let fx = fixture();
        let file_id = FileId::new("fid-note");
        let body = b"# Note\n\nlocally newer\n";
        put_file(&fx.root, "Note.md", body);

        let manifest = Manifest::open_in_memory().unwrap();
        manifest
            .upsert(&ManifestEntry {
                file_id: file_id.clone(),
                rel_path: "Note.md".into(),
                vv: vv_of(&[(&dev(), 2)]), // local ahead
                content_hash: Some(ContentHash::new(content_hash_hex(body))),
                synced_hash: Some(ContentHash::new("stale-base")),
                deleted: false,
            })
            .unwrap();

        let provider = MockProvider::default();
        let engine = SyncEngine::new(fx.root, manifest, WriteLog::new(), dev(), provider);

        // Remote only has {local:1} → local {local:2} dominates → push.
        let change = RemoteChange {
            file_id: file_id.clone(),
            vv: vv_of(&[(&dev(), 1)]),
            size: body.len() as u64,
            deleted: false,
        };
        let outcome = engine.reconcile_remote(&change).await.unwrap();
        assert_eq!(outcome, ReconcileOutcome::Pushed { file_id: file_id.clone() });

        let pushed = engine.provider().pushed();
        assert_eq!(pushed.len(), 1);
        assert_eq!(pushed[0].0, file_id);
        assert_eq!(pushed[0].1, vv_of(&[(&dev(), 2)]));
        assert_eq!(pushed[0].2, body);
        // The pushed bytes are now the synced base.
        let entry = engine.manifest().by_file_id(&file_id).unwrap().unwrap();
        assert_eq!(entry.synced_hash, Some(ContentHash::new(content_hash_hex(body))));
    }

    #[tokio::test]
    async fn concurrent_writes_byte_exact_conflict_copy_and_never_overwrites_primary() {
        let fx = fixture();
        let file_id = FileId::new("fid-note");
        let local_bytes = b"# Shared\n\nedited on this machine\n";
        let remote_bytes = b"# Shared\n\nedited on the other machine\n";
        put_file(&fx.root, "Shared.md", local_bytes);

        let manifest = Manifest::open_in_memory().unwrap();
        manifest
            .upsert(&ManifestEntry {
                file_id: file_id.clone(),
                rel_path: "Shared.md".into(),
                vv: vv_of(&[(&dev(), 2), (&remote_dev(), 1)]),
                content_hash: Some(ContentHash::new(content_hash_hex(local_bytes))),
                synced_hash: Some(ContentHash::new("base")),
                deleted: false,
            })
            .unwrap();

        // The provider holds the remote bytes; a concurrent reconcile writes them to a conflict copy.
        let provider = MockProvider::with_blob(&file_id, remote_bytes);
        let engine = SyncEngine::new(fx.root, manifest, WriteLog::new(), dev(), provider);

        // {local:2, remote:1} vs {local:1, remote:2} → neither dominates → Concurrent.
        let change = RemoteChange {
            file_id: file_id.clone(),
            vv: vv_of(&[(&dev(), 1), (&remote_dev(), 2)]),
            size: remote_bytes.len() as u64,
            deleted: false,
        };
        let outcome = engine.reconcile_remote(&change).await.unwrap();
        let conflict_path = match outcome {
            ReconcileOutcome::Conflict { file_id: fid, conflict_path } => {
                assert_eq!(fid, file_id);
                conflict_path
            }
            other => panic!("expected Conflict, got {other:?}"),
        };

        // The primary file still holds THIS machine's bytes — never overwritten (D-14, SYNC-02).
        assert_eq!(std::fs::read(engine.root.path().join("Shared.md")).unwrap(), local_bytes);
        // The conflict copy holds the REMOTE bytes byte-exact, under the shared naming contract.
        assert!(conflict_path.contains(crate::naming::CONFLICT_INFIX.trim()));
        assert_eq!(std::fs::read(engine.root.path().join(&conflict_path)).unwrap(), remote_bytes);
        // Nothing was pushed (a concurrent reconcile never pushes the primary).
        assert!(engine.provider().pushed().is_empty());
        // Exactly the primary + one conflict copy exist on disk.
        let mut names: Vec<_> = std::fs::read_dir(engine.root.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.'))
            .collect();
        names.sort();
        assert_eq!(names.len(), 2, "primary + one conflict copy, got {names:?}");
        assert!(names.contains(&"Shared.md".to_string()));

        // The primary file_id's VV was merged (concurrency not re-flagged); the copy is a fresh file.
        let primary = engine.manifest().by_file_id(&file_id).unwrap().unwrap();
        assert_eq!(primary.rel_path, "Shared.md");
        assert_eq!(primary.vv, vv_of(&[(&dev(), 2), (&remote_dev(), 2)]), "primary VV merged");
        let copy = engine.manifest().by_path(&conflict_path).unwrap().unwrap();
        assert_ne!(copy.file_id, file_id, "conflict copy is a fresh, distinct file_id (Pitfall 3)");
        assert_eq!(copy.vv, vv_of(&[(&dev(), 1)]), "conflict copy has a fresh single-device VV");
    }

    #[tokio::test]
    async fn resolve_concurrent_create_dedups_identical_bytes() {
        // Two machines independently create the same note with IDENTICAL content → not a conflict.
        let fx = fixture();
        let local_id = FileId::new("fid-local");
        let remote_id = FileId::new("fid-remote");
        let bytes = b"# Shared\n\nsame bytes both sides\n";
        put_file(&fx.root, "Shared.md", bytes);

        let manifest = Manifest::open_in_memory().unwrap();
        manifest
            .upsert(&ManifestEntry {
                file_id: local_id,
                rel_path: "Shared.md".into(),
                vv: vv_of(&[(&dev(), 1)]),
                content_hash: Some(ContentHash::new(content_hash_hex(bytes))),
                synced_hash: Some(ContentHash::new(content_hash_hex(bytes))),
                deleted: false,
            })
            .unwrap();
        let provider = MockProvider::with_blob(&remote_id, bytes);
        let engine = SyncEngine::new(fx.root, manifest, WriteLog::new(), dev(), provider);

        let got = engine
            .resolve_concurrent_create(&remote_id, &vv_of(&[(&remote_dev(), 1)]), "Shared.md")
            .await
            .unwrap();
        assert_eq!(got, None, "identical concurrent create must not write a conflict copy");
        let names: Vec<_> = std::fs::read_dir(engine.root.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.'))
            .collect();
        assert_eq!(names, vec!["Shared.md".to_string()], "no conflict copy for identical content");
    }

    #[tokio::test]
    async fn resolve_concurrent_create_writes_conflict_copy_for_divergent_bytes() {
        // Two machines created the same path with DIFFERENT content → lossless conflict copy.
        let fx = fixture();
        let local_id = FileId::new("fid-local");
        let remote_id = FileId::new("fid-remote");
        let local_bytes = b"# Shared\n\nmy create\n";
        let remote_bytes = b"# Shared\n\ntheir create\n";
        put_file(&fx.root, "Shared.md", local_bytes);

        let manifest = Manifest::open_in_memory().unwrap();
        manifest
            .upsert(&ManifestEntry {
                file_id: local_id.clone(),
                rel_path: "Shared.md".into(),
                vv: vv_of(&[(&dev(), 1)]),
                content_hash: Some(ContentHash::new(content_hash_hex(local_bytes))),
                synced_hash: Some(ContentHash::new(content_hash_hex(local_bytes))),
                deleted: false,
            })
            .unwrap();
        let provider = MockProvider::with_blob(&remote_id, remote_bytes);
        let engine = SyncEngine::new(fx.root, manifest, WriteLog::new(), dev(), provider);

        let conflict_rel = engine
            .resolve_concurrent_create(&remote_id, &vv_of(&[(&remote_dev(), 1)]), "Shared.md")
            .await
            .unwrap()
            .expect("a divergent concurrent create must produce a conflict copy");

        // Primary keeps my bytes; the copy holds theirs, byte-exact.
        assert_eq!(std::fs::read(engine.root.path().join("Shared.md")).unwrap(), local_bytes);
        assert_eq!(std::fs::read(engine.root.path().join(&conflict_rel)).unwrap(), remote_bytes);
        // The remote file_id now lives at the conflict copy path with the remote VV → reconciles as a
        // normal distinct file (no re-conflict, Pitfall 3).
        let copy = engine.manifest().by_file_id(&remote_id).unwrap().unwrap();
        assert_eq!(copy.rel_path, conflict_rel);
        assert_eq!(copy.vv, vv_of(&[(&remote_dev(), 1)]));
        assert_eq!(engine.manifest().by_path("Shared.md").unwrap().unwrap().file_id, local_id);
    }

    #[tokio::test]
    async fn equal_vectors_skip() {
        let fx = fixture();
        let file_id = FileId::new("fid-note");
        put_file(&fx.root, "Note.md", b"body");
        let manifest = Manifest::open_in_memory().unwrap();
        manifest
            .upsert(&ManifestEntry {
                file_id: file_id.clone(),
                rel_path: "Note.md".into(),
                vv: vv_of(&[(&dev(), 1)]),
                content_hash: Some(ContentHash::new(content_hash_hex(b"body"))),
                synced_hash: Some(ContentHash::new(content_hash_hex(b"body"))),
                deleted: false,
            })
            .unwrap();
        let engine = SyncEngine::new(fx.root, manifest, WriteLog::new(), dev(), MockProvider::default());
        let change = RemoteChange {
            file_id,
            vv: vv_of(&[(&dev(), 1)]),
            size: 4,
            deleted: false,
        };
        assert_eq!(engine.reconcile_remote(&change).await.unwrap(), ReconcileOutcome::Skip);
    }

    #[tokio::test]
    async fn detect_finds_new_file_and_bumps_once() {
        let fx = fixture();
        put_file(&fx.root, "Fresh.md", b"brand new\n");
        let manifest = Manifest::open_in_memory().unwrap();
        let engine = SyncEngine::new(fx.root, manifest, WriteLog::new(), dev(), MockProvider::default());

        let changes = engine.detect_local_changes().unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].rel_path, "Fresh.md");
        assert_eq!(changes[0].vv.get(&dev()), 1, "first observation bumps exactly once");

        // Re-scanning the same unchanged bytes must NOT bump again (idempotent, no loop).
        let again = engine.detect_local_changes().unwrap();
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].vv.get(&dev()), 1, "re-scan of unpushed edit does not double-bump");
    }

    #[tokio::test]
    async fn detect_skips_a_sync_applied_file() {
        let fx = fixture();
        let bytes = b"synced from remote\n";
        put_file(&fx.root, "Applied.md", bytes);
        let manifest = Manifest::open_in_memory().unwrap();
        // synced_hash == the on-disk hash → this is a prior sync-apply, not a local edit.
        manifest
            .upsert(&ManifestEntry {
                file_id: FileId::new("fid-applied"),
                rel_path: "Applied.md".into(),
                vv: vv_of(&[(&remote_dev(), 1)]),
                content_hash: Some(ContentHash::new(content_hash_hex(bytes))),
                synced_hash: Some(ContentHash::new(content_hash_hex(bytes))),
                deleted: false,
            })
            .unwrap();
        let engine = SyncEngine::new(fx.root, manifest, WriteLog::new(), dev(), MockProvider::default());
        assert!(engine.detect_local_changes().unwrap().is_empty(), "sync-apply must not re-detect (Pattern 4)");
    }
}
