//! The on-the-wire / at-rest data model for the custom sync backend.
//!
//! PLAINTEXT-PATH-FREE INVARIANT (D-06): no struct in this module carries a plaintext path, file
//! name, or relative path. The server indexes blobs by an opaque `file_id` only; the real path
//! lives exclusively inside the client-side-decrypted `meta_ct` ciphertext (see
//! `sync_crypto::PathMeta`). A grep gate in the plan's verify step enforces this on `BlobRecord`.

use serde::{Deserialize, Serialize};

/// One stored object. `meta_ct` and `blob_ct` are ciphertext under E2E; the server never learns
/// the path or content. `vv_summary` is an opaque serialized version-vector blob the server uses
/// only for change advertisement, never for conflict resolution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobRecord {
    pub file_id: String,
    pub meta_ct: Vec<u8>,
    pub blob_ct: Vec<u8>,
    pub size: u64,
    pub vv_summary: Vec<u8>,
}

/// A built-in local account (AUTH-01, D-09). Stores the argon2id PHC hash only — never a password.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub username: String,
    /// argon2id PHC string (`$argon2id$v=19$...`). Hash only; the password is never stored.
    pub argon2_phc: String,
}

/// Opaque, random, server-revocable session/refresh token (D-07 server side). Compared server-side;
/// the client holds it in the OS keychain only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpaqueToken(pub String);

/// A vault's server-side record carrying the authenticated E2E flag (03-RESEARCH Pattern 6). The
/// server cannot flip `e2e` to false without the key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultRecord {
    pub vault_id: String,
    pub e2e: bool,
}
