//! sync-server — axum opaque-id blob store + argon2id accounts for the default `SyncProvider`
//! backend; in-repo, tested on localhost, with owner-gated deploy (D-03/D-09/D-15).
//!
//! The data model (`model`) is plaintext-path-free (D-06). `accounts` hashes passwords server-side
//! with argon2id and issues opaque tokens (AUTH-01). `store` is the blind SQLite ciphertext store.
//! `router::build` assembles the axum service with a per-user token auth extractor on every data
//! route; `open_store` opens the SQLite backing file for a server instance.

use std::path::Path;

pub mod accounts;
pub mod model;
pub mod router;
pub mod store;

pub use model::{Account, BlobRecord, OpaqueToken, VaultRecord};
pub use store::{Store, StoreError};

/// Open (creating if needed) the SQLite store backing a server instance, under `dir`.
pub fn open_store(dir: &Path) -> Result<Store, StoreError> {
    std::fs::create_dir_all(dir).map_err(|_| StoreError::Backend)?;
    let db_file = dir.join("sync-server.sqlite3");
    let conn = rusqlite::Connection::open(db_file).map_err(|_| StoreError::Backend)?;
    Store::new(conn)
}
