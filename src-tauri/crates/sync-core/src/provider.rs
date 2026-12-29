//! The `SyncProvider` trait — the single transport abstraction both the custom backend and the git
//! provider implement (D-15). The engine (change-detect, version-vector merge, conflict copy) is
//! provider-agnostic; swapping git for the custom backend changes only transport, so nothing is
//! hardcoded-endpoint-only (03-RESEARCH Pattern 1). Method bodies land in later plans.

use crate::error::SyncError;
use crate::types::FileId;
use crate::vv::VersionVector;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// Opaque "where the caller last synced to" marker. The custom backend fills this with a server
/// sequence token; the git provider with a rev. `None`/empty means "from the beginning".
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncCursor {
    pub token: Option<String>,
}

/// One remote change advertised by [`SyncProvider::changes_since`]. Under E2E, `file_id` is opaque
/// and the blob/meta behind it are ciphertext (D-06); this record itself carries no plaintext path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteChange {
    pub file_id: FileId,
    pub vv: VersionVector,
    pub size: u64,
    pub deleted: bool,
}

/// Provider-agnostic sync transport. Two impls will exist: a custom axum backend
/// (reqwest 0.13 + netpolicy) and a git provider (git2 0.21).
///
/// Blobs crossing these methods are **ciphertext under E2E** — this trait never sees plaintext
/// paths or content; path logic stays client-side against the decrypted manifest.
#[async_trait]
pub trait SyncProvider: Send + Sync {
    /// Remote changes since `cursor` (opaque file_ids + version vectors; encrypted meta under E2E).
    async fn changes_since(&self, cursor: &SyncCursor) -> Result<Vec<RemoteChange>, SyncError>;

    /// Fetch the blob bytes for `id` (ciphertext under E2E).
    async fn fetch_blob(&self, id: &FileId) -> Result<Vec<u8>, SyncError>;

    /// Push `bytes` for `id` carrying its version vector `vv` (ciphertext under E2E).
    async fn push_blob(&self, id: &FileId, vv: &VersionVector, bytes: &[u8]) -> Result<(), SyncError>;

    /// Tombstone `id` at version `vv`.
    async fn delete(&self, id: &FileId, vv: &VersionVector) -> Result<(), SyncError>;
}
