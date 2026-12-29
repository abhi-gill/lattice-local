//! The `CustomBackendProvider` — the default [`SyncProvider`] (D-15), talking to the in-repo axum
//! sync-server (03-09) over the hardened `brain-client` HTTP client (D-01/D-02).
//!
//! The transport reuses the hardened `netpolicy` client VERBATIM: the SSRF/DNS-pin resolver and the
//! no-follow client-level behavior are inherited, never re-derived here, so the sync client can
//! never be rebound to a forbidden address and never chases a hop to an internal host (T-03-11-1).
//! The configured endpoint is vetted once with `netpolicy::validate_endpoint`, and every request
//! carries the account's Bearer token from an injected token source (keychain read happens in the
//! Tauri layer, 03-16 — here the token is injected, D-13).
//!
//! Wire contract (03-09 `sync-server/src/router.rs`):
//!   GET    /v1/changes?since=<seq>  (Bearer) -> [{file_id, vv_summary, size, deleted}]
//!   GET    /v1/blobs/{file_id}      (Bearer) -> {meta_ct, blob_ct}
//!   PUT    /v1/blobs/{file_id}      (Bearer) {meta_ct, blob_ct, vv_summary}
//!   DELETE /v1/blobs/{file_id}      (Bearer)
//!
//! Under E2E (03-10/03-15) `meta_ct`/`blob_ct` are ciphertext and `vv_summary` is an opaque
//! serialized version vector. For the MVP thin slice this provider is crypto-agnostic: it ships
//! whatever opaque bytes it is handed and the server stays blind either way (D-06).

use async_trait::async_trait;
use brain_client::netpolicy::validate_endpoint;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use crate::error::SyncError;
use crate::provider::{RemoteChange, SyncCursor, SyncProvider};
use crate::types::FileId;
use crate::vv::VersionVector;

/// An injected source of the account's current Bearer token. The real implementation reads the OS
/// keychain in the Tauri layer (03-16, D-13); tests/harness inject a closure returning a fixed
/// session token. Kept behind an `Arc<dyn Fn>` so the provider is `Send + Sync` without holding the
/// secret's storage itself.
pub type TokenProvider = Arc<dyn Fn() -> String + Send + Sync>;

/// The default sync transport: a hardened HTTP client + a validated base endpoint + an injected
/// token source. Generic path/lookup logic stays client-side (D-06); this type only moves opaque
/// bytes to and from the server.
pub struct CustomBackendProvider {
    client: reqwest::Client,
    /// Base origin, e.g. `http://127.0.0.1:PORT` (no trailing slash). Validated at construction.
    base: String,
    token: TokenProvider,
}

// ---- wire payloads (mirror sync-server/src/router.rs) ----------------------------------------

#[derive(Serialize)]
struct BlobUpload {
    meta_ct: Vec<u8>,
    blob_ct: Vec<u8>,
    vv_summary: Vec<u8>,
}

#[derive(Deserialize)]
struct BlobBody {
    meta_ct: Vec<u8>,
    blob_ct: Vec<u8>,
}

#[derive(Deserialize)]
struct ChangeDto {
    file_id: String,
    vv_summary: Vec<u8>,
    size: u64,
    deleted: bool,
}

impl CustomBackendProvider {
    /// Build a provider for `endpoint`, carrying the token from `token`, reusing the hardened client
    /// (D-01/D-02). `allow_private` gates loopback/private targets (true for the localhost test
    /// server; false in production unless the user opted the endpoint in). The endpoint is vetted
    /// here and the connection is re-vetted at dial time by the pinned resolver inside the client.
    pub fn new(endpoint: &str, token: TokenProvider, allow_private: bool) -> Result<Self, SyncError> {
        // Vet scheme / userinfo / address class up front (domain names are re-vetted at connect).
        validate_endpoint(endpoint, allow_private).map_err(|_| SyncError::Transport)?;
        let client =
            brain_client::netpolicy::build_http_client(allow_private).map_err(|_| SyncError::Transport)?;
        Ok(Self { client, base: endpoint.trim_end_matches('/').to_string(), token })
    }

    fn bearer(&self) -> String {
        (self.token)()
    }

    /// Raw GET of one object: `(meta_ct, blob_ct)`. The path/content interpretation is the caller's.
    async fn get_object(&self, id: &FileId) -> Result<(Vec<u8>, Vec<u8>), SyncError> {
        let url = format!("{}/v1/blobs/{}", self.base, id.as_str());
        let resp = self
            .client
            .get(&url)
            .bearer_auth(self.bearer())
            .send()
            .await
            .map_err(|_| SyncError::Transport)?;
        if !resp.status().is_success() {
            return Err(SyncError::Transport);
        }
        let body: BlobBody = resp.json().await.map_err(|_| SyncError::Transport)?;
        Ok((body.meta_ct, body.blob_ct))
    }

    /// Raw PUT of one object with its opaque `meta`, version vector, and `blob` bytes.
    async fn put_object(
        &self,
        id: &FileId,
        vv: &VersionVector,
        meta: &[u8],
        blob: &[u8],
    ) -> Result<(), SyncError> {
        let vv_summary = serde_json::to_vec(vv).map_err(|_| SyncError::Transport)?;
        let url = format!("{}/v1/blobs/{}", self.base, id.as_str());
        let resp = self
            .client
            .put(&url)
            .bearer_auth(self.bearer())
            .json(&BlobUpload { meta_ct: meta.to_vec(), blob_ct: blob.to_vec(), vv_summary })
            .send()
            .await
            .map_err(|_| SyncError::Transport)?;
        if !resp.status().is_success() {
            return Err(SyncError::Transport);
        }
        Ok(())
    }

    /// Push `bytes` for `id` carrying its client-side `rel_path` as the object's `meta_ct` and its
    /// `vv`. This is the path-bearing push the engine's `push_blob` cannot express (its signature
    /// has no path); the two-machine harness uses it so a brand-new file's location travels to the
    /// peer, which rebuilds its manifest path from the returned meta. Under E2E (03-15) the caller
    /// hands encrypted meta here instead of a plaintext path; the provider is agnostic.
    pub async fn push_note(
        &self,
        id: &FileId,
        vv: &VersionVector,
        rel_path: &str,
        bytes: &[u8],
    ) -> Result<(), SyncError> {
        self.put_object(id, vv, rel_path.as_bytes(), bytes).await
    }

    /// Resolve the client-side `rel_path` an object was pushed with, from its `meta_ct`. The peer
    /// calls this for a brand-new remote `file_id` to learn where to apply it (D-06: path lives in
    /// meta, never in a server column).
    pub async fn fetch_path(&self, id: &FileId) -> Result<String, SyncError> {
        let (meta, _blob) = self.get_object(id).await?;
        String::from_utf8(meta).map_err(|_| SyncError::Transport)
    }

    /// E2E push (03-15, D-06): ship the already-encrypted `meta_ct` (the opaque path-meta record)
    /// and `blob_ct` (the age content envelope) for `id` under its version vector. Unlike
    /// [`push_note`], the meta is arbitrary ciphertext bytes (not a UTF-8 path), so the server stores
    /// only opaque id + ciphertext and never sees a plaintext path or body.
    ///
    /// [`push_note`]: CustomBackendProvider::push_note
    pub async fn push_object(
        &self,
        id: &FileId,
        vv: &VersionVector,
        meta_ct: &[u8],
        blob_ct: &[u8],
    ) -> Result<(), SyncError> {
        self.put_object(id, vv, meta_ct, blob_ct).await
    }

    /// E2E fetch (03-15, D-06): the stored `(meta_ct, blob_ct)` ciphertext for `id`. The caller
    /// decrypts meta to recover the path and decrypts the content client-side; the provider stays
    /// crypto-agnostic (it moves opaque bytes only).
    pub async fn fetch_object(&self, id: &FileId) -> Result<(Vec<u8>, Vec<u8>), SyncError> {
        self.get_object(id).await
    }
}

#[async_trait]
impl SyncProvider for CustomBackendProvider {
    async fn changes_since(&self, cursor: &SyncCursor) -> Result<Vec<RemoteChange>, SyncError> {
        // The server's cursor is an integer sequence; `None`/non-numeric means "from the beginning".
        let since = cursor.token.as_deref().and_then(|t| t.parse::<i64>().ok()).unwrap_or(0);
        let url = format!("{}/v1/changes?since={}", self.base, since);
        let resp = self
            .client
            .get(&url)
            .bearer_auth(self.bearer())
            .send()
            .await
            .map_err(|_| SyncError::Transport)?;
        if !resp.status().is_success() {
            return Err(SyncError::Transport);
        }
        let dtos: Vec<ChangeDto> = resp.json().await.map_err(|_| SyncError::Transport)?;
        dtos.into_iter()
            .map(|d| {
                let vv = if d.vv_summary.is_empty() {
                    VersionVector::new()
                } else {
                    serde_json::from_slice(&d.vv_summary).map_err(|_| SyncError::Transport)?
                };
                Ok(RemoteChange { file_id: FileId::new(d.file_id), vv, size: d.size, deleted: d.deleted })
            })
            .collect()
    }

    async fn fetch_blob(&self, id: &FileId) -> Result<Vec<u8>, SyncError> {
        let (_meta, blob) = self.get_object(id).await?;
        Ok(blob)
    }

    async fn push_blob(&self, id: &FileId, vv: &VersionVector, bytes: &[u8]) -> Result<(), SyncError> {
        // Trait-level push carries no client path (the signature has none); send empty meta. The
        // harness/engine uses `push_note` when a path must travel. Re-pushing an existing object
        // this way is a no-op on its stored meta only in the MVP; crypto meta wiring is 03-15.
        self.put_object(id, vv, &[], bytes).await
    }

    async fn delete(&self, id: &FileId, _vv: &VersionVector) -> Result<(), SyncError> {
        let url = format!("{}/v1/blobs/{}", self.base, id.as_str());
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(self.bearer())
            .send()
            .await
            .map_err(|_| SyncError::Transport)?;
        if !resp.status().is_success() {
            return Err(SyncError::Transport);
        }
        Ok(())
    }
}
