//! E2E-aware sync: encrypt content + path-meta before push, decrypt on pull, keyless lockout
//! (03-15, SYNC-03, D-06/D-07, 03-RESEARCH Patterns 5/6).
//!
//! [`E2eSync`] wraps a [`SyncEngine`] bound to the custom backend (E2E is custom-backend-only, D-11)
//! plus this device's optional Vault Data Key and the vault's authenticated E2E state. When E2E is
//! on it makes the server store ONLY ciphertext:
//!   - **push** assigns/looks up the opaque random `file_id` (minted by the engine's change-detect,
//!     stable across renames — D-06), seals the note bytes with [`encrypt_content`] and the per-file
//!     [`PathMeta`] (plaintext path + VV + hash) with [`encrypt_meta`], and PUTs only
//!     `{file_id, meta_ct, blob_ct}` — the plaintext path never leaves the client;
//!   - **pull** fetches the ciphertext, [`decrypt_meta`]s to recover the path (this is the real home
//!     of the "new-remote-file path from decrypted meta" step the 03-11 harness stubbed — a
//!     brand-new remote file resolves its path from `meta_ct`, never a pre-seeded manifest),
//!     [`decrypt_content`]s the body, and applies it through the engine's hardened
//!     [`apply_remote`] (atomic_write + WriteLog — the SAME write path, no second writer);
//!   - a **rename** re-encrypts meta only under the SAME `file_id` (D-06).
//!
//! The D-07 no-plaintext-fallback guard is enforced up front: a device with no VDK (no device key,
//! no recovery) on an e2e vault is [`E2eGuard::Locked`] and every `sync_once`/`rename` returns
//! [`SyncError::E2eLocked`] WITHOUT writing or requesting a single plaintext byte.
//!
//! Behind the off-by-default `neg_server_sees_plaintext` cargo feature (declared in 03-05, NEVER in
//! any `default` set — 03-18 audit S7) the seal step pushes PLAINTEXT path-meta + body instead of
//! ciphertext. That is the catastrophic negative control the `server_sees_only_ciphertext` test must
//! FAIL (run by 03-18's run-negative-controls).

use std::collections::BTreeMap;

use crate::apply::{apply_remote, content_hash_hex};
use crate::conflict::{now_timestamp, write_conflict_copy};
use crate::engine::SyncEngine;
use crate::error::SyncError;
use crate::manifest::ManifestEntry;
use crate::naming::device_short;
use crate::provider::{SyncCursor, SyncProvider};
use crate::providers::custom::CustomBackendProvider;
use crate::types::{ContentHash, DeviceId, FileId};
use crate::vv::{VersionVector, VvOrder};
use sync_crypto::{decrypt_content, decrypt_meta, E2eGuard, E2eState, PathMeta, Vdk};
// The content/meta sealers are only used on the real (non-negative-control) push path; under the
// off-by-default `neg_server_sees_plaintext` mutation the seal step pushes plaintext instead.
#[cfg(not(feature = "neg_server_sees_plaintext"))]
use sync_crypto::{encrypt_content, encrypt_meta};

/// An E2E-aware sync driver over the custom backend. Holds the engine, this device's optional VDK
/// (`None` = keyless → locked), and the vault's authenticated E2E state.
pub struct E2eSync {
    engine: SyncEngine<CustomBackendProvider>,
    /// `Some` when this device holds the VDK (via its device key or a recovered identity); `None`
    /// means keyless — the D-07 locked state on an e2e vault.
    vdk: Option<Vdk>,
    e2e: E2eState,
}

impl E2eSync {
    /// Bind an E2E driver to `engine` with this device's `vdk` (None = keyless) and the vault `e2e`
    /// state.
    pub fn new(engine: SyncEngine<CustomBackendProvider>, vdk: Option<Vdk>, e2e: E2eState) -> Self {
        Self { engine, vdk, e2e }
    }

    /// The underlying engine (change-detect, manifest, provider) — for assertions/inspection.
    pub fn engine(&self) -> &SyncEngine<CustomBackendProvider> {
        &self.engine
    }

    /// The device-local E2E guard: `Locked` iff the vault's authenticated e2e flag is on and this
    /// device holds neither a device key (the VDK) nor a recovery kit (D-07).
    pub fn guard(&self) -> E2eGuard {
        // `has_recovery` is folded into VDK availability here: a recovered device has already
        // unwrapped the VDK, so `vdk.is_some()` is the decisive "can decrypt" signal.
        E2eGuard::for_device(self.e2e.enabled, self.vdk.is_some(), false)
    }

    /// One bounded E2E sync pass: push local edits (encrypted), then pull + apply remote changes
    /// (decrypted). Returns whether any work happened (quiescence when false on both machines).
    ///
    /// D-07: a locked (keyless) device refuses up front with `sync/e2e_locked` and writes NOTHING —
    /// no push, no fetch, no decrypted-looking bytes.
    pub async fn sync_once(&self) -> Result<bool, SyncError> {
        if self.guard().is_locked() {
            return Err(SyncError::E2eLocked);
        }
        let pushed = self.push_local_changes().await?;
        let pulled = self.pull_remote_changes().await?;
        Ok(pushed || pulled)
    }

    /// Record a rename as a meta-only re-encrypt under the SAME `file_id` (D-06). The caller has
    /// already moved the file on disk to `new_rel`; this updates the local manifest path and
    /// re-seals the per-file meta (and content) under the stable opaque id.
    pub async fn rename(&self, file_id: &FileId, new_rel: &str) -> Result<(), SyncError> {
        if self.guard().is_locked() {
            return Err(SyncError::E2eLocked);
        }
        let vdk = self.vdk.as_ref().ok_or(SyncError::E2eLocked)?;
        self.engine.manifest().rename(file_id, new_rel)?;
        let entry = self.engine.manifest().by_file_id(file_id)?.ok_or(SyncError::Storage)?;
        let bytes = std::fs::read(self.engine.root().path().join(new_rel)).map_err(|_| SyncError::Storage)?;
        let hash = content_hash_hex(&bytes);
        let (meta_ct, blob_ct) = seal(vdk, file_id, new_rel, &entry.vv, &hash, &bytes);
        self.engine.provider().push_object(file_id, &entry.vv, &meta_ct, &blob_ct).await?;
        self.engine.manifest().set_synced_hash(file_id, &hash)?;
        Ok(())
    }

    /// Detect local edits and push each as `{file_id, meta_ct, blob_ct}` ciphertext (D-06).
    async fn push_local_changes(&self) -> Result<bool, SyncError> {
        let vdk = self.vdk.as_ref().ok_or(SyncError::E2eLocked)?;
        let mut did = false;
        for lc in self.engine.detect_local_changes()? {
            let (meta_ct, blob_ct) = seal(vdk, &lc.file_id, &lc.rel_path, &lc.vv, &lc.content_hash, &lc.bytes);
            self.engine.provider().push_object(&lc.file_id, &lc.vv, &meta_ct, &blob_ct).await?;
            // The pushed bytes are now the synced base → next change-detect won't re-fire (Pattern 4).
            self.engine.manifest().set_synced_hash(&lc.file_id, &lc.content_hash)?;
            did = true;
        }
        Ok(did)
    }

    /// Pull advertised remote changes; decrypt meta → path + content → bytes, then reconcile by
    /// version-vector dominance against the local manifest, applying through the engine's hardened
    /// atomic apply (D-01). A brand-new remote file's path is recovered from decrypted meta (D-06).
    async fn pull_remote_changes(&self) -> Result<bool, SyncError> {
        let vdk = self.vdk.as_ref().ok_or(SyncError::E2eLocked)?;
        let changes = self.engine.provider().changes_since(&SyncCursor::default()).await?;
        let mut did = false;
        for ch in &changes {
            if ch.deleted {
                continue;
            }
            let local = self.engine.manifest().by_file_id(&ch.file_id)?;
            let local_vv = local.as_ref().map(|e| e.vv.clone()).unwrap_or_default();
            match local_vv.compare(&ch.vv) {
                VvOrder::Equal => {}
                VvOrder::Dominates => {
                    // Local strictly newer → re-push our (encrypted) bytes from the manifest path.
                    if let Some(entry) = &local {
                        let bytes = std::fs::read(self.engine.root().path().join(&entry.rel_path))
                            .map_err(|_| SyncError::Storage)?;
                        let hash = content_hash_hex(&bytes);
                        let (meta_ct, blob_ct) =
                            seal(vdk, &entry.file_id, &entry.rel_path, &entry.vv, &hash, &bytes);
                        self.engine
                            .provider()
                            .push_object(&entry.file_id, &entry.vv, &meta_ct, &blob_ct)
                            .await?;
                        self.engine.manifest().set_synced_hash(&entry.file_id, &hash)?;
                        did = true;
                    }
                }
                VvOrder::DominatedBy => {
                    self.apply_remote_decrypted(vdk, ch, local.as_ref()).await?;
                    did = true;
                }
                VvOrder::Concurrent => {
                    self.apply_conflict_decrypted(vdk, ch, local.as_ref()).await?;
                    did = true;
                }
            }
        }
        Ok(did)
    }

    /// Fetch + decrypt a remote change and fast-forward it onto disk at the path recovered from its
    /// decrypted meta (D-06). A path owned by a DIFFERENT local file_id is a concurrent *create* →
    /// lossless conflict copy (D-14), never a silent overwrite.
    async fn apply_remote_decrypted(
        &self,
        vdk: &Vdk,
        ch: &crate::provider::RemoteChange,
        local: Option<&ManifestEntry>,
    ) -> Result<(), SyncError> {
        let (meta_ct, blob_ct) = self.engine.provider().fetch_object(&ch.file_id).await?;
        let meta = decrypt_meta(vdk, ch.file_id.as_str(), &meta_ct).map_err(|_| SyncError::Storage)?;
        let plain = decrypt_content(vdk, ch.file_id.as_str(), &blob_ct).map_err(|_| SyncError::Storage)?;
        let rel = meta.path;

        // Brand-new remote file whose path already belongs to a different file_id → concurrent create.
        if local.is_none() {
            if let Some(existing) = self.engine.manifest().by_path(&rel)? {
                if existing.file_id != ch.file_id {
                    return self.write_conflict(&ch.file_id, &existing.rel_path, &plain, &ch.vv);
                }
            }
        }

        let applied = apply_remote(self.engine.root(), self.engine.write_log(), &rel, &plain)?;
        let mut vv = local.map(|e| e.vv.clone()).unwrap_or_default();
        vv.merge(&ch.vv);
        self.engine.manifest().upsert(&ManifestEntry {
            file_id: ch.file_id.clone(),
            rel_path: rel,
            vv,
            content_hash: Some(ContentHash::new(applied.clone())),
            synced_hash: Some(ContentHash::new(applied)),
            deleted: false,
        })?;
        Ok(())
    }

    /// A concurrent edit on the SAME file_id → resolve LOSSLESSLY (D-14): the primary keeps this
    /// machine's bytes; the decrypted remote bytes land in a byte-exact `*.conflict` sibling. Merge
    /// the VVs on the primary and register the copy as a fresh distinct file (Pitfall 3).
    async fn apply_conflict_decrypted(
        &self,
        vdk: &Vdk,
        ch: &crate::provider::RemoteChange,
        local: Option<&ManifestEntry>,
    ) -> Result<(), SyncError> {
        let entry = local.ok_or(SyncError::Storage)?.clone();
        let (_meta_ct, blob_ct) = self.engine.provider().fetch_object(&ch.file_id).await?;
        let plain = decrypt_content(vdk, ch.file_id.as_str(), &blob_ct).map_err(|_| SyncError::Storage)?;

        let dev = device_short(
            ch.vv
                .leading_device(&entry.vv)
                .as_ref()
                .map(DeviceId::as_str)
                .unwrap_or_else(|| self.engine.device_id().as_str()),
        );
        let conflict_rel = write_conflict_copy(
            self.engine.root(),
            self.engine.write_log(),
            &entry.rel_path,
            &plain,
            &dev,
            &now_timestamp(),
        )?;
        let applied = content_hash_hex(&plain);

        // Merge the remote VV onto the primary so the concurrency is not re-flagged.
        let mut vv = entry.vv.clone();
        vv.merge(&ch.vv);
        self.engine.manifest().upsert(&ManifestEntry { vv, ..entry })?;

        // Register the conflict copy as a fresh terminal distinct file (never re-conflicts).
        let mut copy_vv = VersionVector::new();
        copy_vv.bump(self.engine.device_id());
        self.engine.manifest().upsert(&ManifestEntry {
            file_id: FileId::generate(),
            rel_path: conflict_rel,
            vv: copy_vv,
            content_hash: Some(ContentHash::new(applied.clone())),
            synced_hash: Some(ContentHash::new(applied)),
            deleted: false,
        })?;
        Ok(())
    }

    /// Write decrypted remote bytes to a byte-exact `*.conflict` sibling of `primary_rel` and
    /// register `remote_id` at the copy path carrying `remote_vv`, so it reconciles as an ordinary
    /// distinct file (concurrent-create resolution, D-14).
    fn write_conflict(
        &self,
        remote_id: &FileId,
        primary_rel: &str,
        plain: &[u8],
        remote_vv: &VersionVector,
    ) -> Result<(), SyncError> {
        let dev = device_short(
            remote_vv
                .devices()
                .into_iter()
                .next_back()
                .as_ref()
                .map(DeviceId::as_str)
                .unwrap_or_else(|| self.engine.device_id().as_str()),
        );
        let conflict_rel = write_conflict_copy(
            self.engine.root(),
            self.engine.write_log(),
            primary_rel,
            plain,
            &dev,
            &now_timestamp(),
        )?;
        let applied = content_hash_hex(plain);
        self.engine.manifest().upsert(&ManifestEntry {
            file_id: remote_id.clone(),
            rel_path: conflict_rel,
            vv: remote_vv.clone(),
            content_hash: Some(ContentHash::new(applied.clone())),
            synced_hash: Some(ContentHash::new(applied)),
            deleted: false,
        })?;
        Ok(())
    }
}

/// Convert a [`VersionVector`] to the structural `BTreeMap<String, u64>` [`PathMeta`] carries (see
/// the `sync_crypto::types` module note — the two serialize identically).
fn vv_to_meta(vv: &VersionVector) -> BTreeMap<String, u64> {
    serde_json::from_value(serde_json::to_value(vv).expect("version vector to json value"))
        .expect("version vector json value to string map")
}

/// Seal a file's path-meta + content for the server (D-06). The returned `(meta_ct, blob_ct)` are
/// the exact bytes PUT under the opaque `file_id`.
///
/// Under the off-by-default `neg_server_sees_plaintext` control the encryption is SKIPPED: the
/// plaintext path-meta JSON and the raw body are pushed, so the server sees plaintext — the
/// catastrophic downgrade that `server_sees_only_ciphertext` must FAIL (03-18). NEVER in a default.
fn seal(
    vdk: &Vdk,
    file_id: &FileId,
    rel_path: &str,
    vv: &VersionVector,
    content_hash: &str,
    bytes: &[u8],
) -> (Vec<u8>, Vec<u8>) {
    let meta = PathMeta {
        path: rel_path.to_string(),
        vv: vv_to_meta(vv),
        content_hash: content_hash.to_string(),
    };

    #[cfg(feature = "neg_server_sees_plaintext")]
    {
        // ── NEGATIVE CONTROL (declared off-by-default in 03-05; wired here for 03-18) ─────────────
        // Encryption is DISABLED: push the plaintext path-meta + body. The server then stores the
        // plaintext path/content canaries and `server_sees_only_ciphertext` FAILS. CATASTROPHIC —
        // this is NEVER in any `default` feature set (03-18 audit S7).
        let _ = (vdk, file_id);
        let meta_pt = serde_json::to_vec(&meta).expect("plaintext path-meta json");
        (meta_pt, bytes.to_vec())
    }
    #[cfg(not(feature = "neg_server_sees_plaintext"))]
    {
        let meta_ct = encrypt_meta(vdk, file_id.as_str(), &meta);
        let blob_ct = encrypt_content(vdk, file_id.as_str(), bytes);
        (meta_ct, blob_ct)
    }
}
