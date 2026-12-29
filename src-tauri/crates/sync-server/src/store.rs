//! SQLite blob/meta store for the custom sync backend (D-04 in-tree rusqlite, D-06 blind store).
//!
//! PLAINTEXT-FREE INVARIANT (D-06): every object is keyed by an opaque `file_id` and carries only
//! ciphertext (`meta_ct` + `blob_ct`) plus an opaque `vv_summary`. The store NEVER persists a
//! plaintext note location or name — the real location lives exclusively inside the client-encrypted
//! `meta_ct`. The plan's grep gate asserts this module names no plaintext-location column.
//!
//! The store is wrapped in a `Mutex<Connection>` so a single owned connection can be shared across
//! axum worker tasks (`Arc<Store>` state); all access is serialized, so there is no SQLITE_BUSY.

use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::model::BlobRecord;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS users(
      id         TEXT PRIMARY KEY,
      username   TEXT UNIQUE NOT NULL,
      argon2_phc TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS tokens(
      token      TEXT PRIMARY KEY,
      user_id    TEXT NOT NULL,
      created_at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS vaults(
      vault_id   TEXT PRIMARY KEY,
      user_id    TEXT NOT NULL,
      e2e        INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS files(
      seq        INTEGER PRIMARY KEY AUTOINCREMENT,
      file_id    TEXT UNIQUE NOT NULL,
      user_id    TEXT NOT NULL,
      meta_ct    BLOB NOT NULL,
      blob_ct    BLOB NOT NULL,
      size       INTEGER NOT NULL,
      vv_summary BLOB NOT NULL,
      deleted    INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS files_by_owner ON files(user_id, seq);
";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("username already taken")]
    DuplicateUser,
    #[error("store backend error")]
    Backend,
}

impl From<rusqlite::Error> for StoreError {
    fn from(_: rusqlite::Error) -> Self {
        StoreError::Backend
    }
}

/// A fetched object: `(owner_user_id, meta_ct, blob_ct, deleted)`.
pub type StoredBlob = (String, Vec<u8>, Vec<u8>, bool);

/// One advertised change for the owner's `GET /v1/changes` feed — opaque ids + enc meta only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub file_id: String,
    pub vv_summary: Vec<u8>,
    pub size: u64,
    pub deleted: bool,
}

/// The server-side ciphertext store. Blind to plaintext; never resolves conflicts (D-06/D-15).
pub struct Store {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").finish_non_exhaustive()
    }
}

impl Store {
    /// Wrap an owned connection and apply the schema. Caller opens the connection (see
    /// `crate::open_store`) so this module stays free of any plaintext-location handling.
    pub fn new(conn: Connection) -> Result<Self, StoreError> {
        conn.pragma_update(None, "journal_mode", "WAL").ok();
        conn.pragma_update(None, "synchronous", "NORMAL").ok();
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().expect("store mutex poisoned")
    }

    // ---- accounts ----------------------------------------------------------------------------

    /// Insert a built-in account (argon2id PHC only; AUTH-01, D-09). Rejects duplicate usernames.
    pub fn create_user(&self, id: &str, username: &str, argon2_phc: &str) -> Result<(), StoreError> {
        let conn = self.lock();
        let taken = conn
            .query_row("SELECT 1 FROM users WHERE username = ?1", params![username], |_| Ok(()))
            .optional()?
            .is_some();
        if taken {
            return Err(StoreError::DuplicateUser);
        }
        conn.execute(
            "INSERT INTO users(id, username, argon2_phc) VALUES (?1, ?2, ?3)",
            params![id, username, argon2_phc],
        )?;
        Ok(())
    }

    /// `(user_id, argon2_phc)` for a username, if the account exists.
    pub fn user_by_username(&self, username: &str) -> Result<Option<(String, String)>, StoreError> {
        let conn = self.lock();
        Ok(conn
            .query_row(
                "SELECT id, argon2_phc FROM users WHERE username = ?1",
                params![username],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    // ---- opaque tokens -----------------------------------------------------------------------

    /// Store an issued opaque token for a user (server-revocable row).
    pub fn insert_token(&self, token: &str, user_id: &str, created_at: i64) -> Result<(), StoreError> {
        self.lock().execute(
            "INSERT INTO tokens(token, user_id, created_at) VALUES (?1, ?2, ?3)",
            params![token, user_id, created_at],
        )?;
        Ok(())
    }

    /// Resolve a bearer token to its owning `user_id`, if valid.
    pub fn user_for_token(&self, token: &str) -> Result<Option<String>, StoreError> {
        let conn = self.lock();
        Ok(conn
            .query_row("SELECT user_id FROM tokens WHERE token = ?1", params![token], |r| r.get(0))
            .optional()?)
    }

    /// Revoke (delete) a token — server-side revocation.
    pub fn revoke_token(&self, token: &str) -> Result<(), StoreError> {
        self.lock().execute("DELETE FROM tokens WHERE token = ?1", params![token])?;
        Ok(())
    }

    // ---- blobs -------------------------------------------------------------------------------

    /// The owning `user_id` of a stored object, if it exists (for the 404-vs-403 decision).
    pub fn blob_owner(&self, file_id: &str) -> Result<Option<String>, StoreError> {
        let conn = self.lock();
        Ok(conn
            .query_row("SELECT user_id FROM files WHERE file_id = ?1", params![file_id], |r| r.get(0))
            .optional()?)
    }

    /// Store (or replace) an owner's ciphertext object. `size` is derived from the ciphertext body;
    /// a replace re-sequences the row so it re-advertises in the owner's change feed.
    pub fn put_blob(
        &self,
        file_id: &str,
        user_id: &str,
        meta_ct: &[u8],
        blob_ct: &[u8],
        vv_summary: &[u8],
    ) -> Result<(), StoreError> {
        let conn = self.lock();
        conn.execute("DELETE FROM files WHERE file_id = ?1", params![file_id])?;
        conn.execute(
            "INSERT INTO files(file_id, user_id, meta_ct, blob_ct, size, vv_summary, deleted)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
            params![file_id, user_id, meta_ct, blob_ct, blob_ct.len() as i64, vv_summary],
        )?;
        Ok(())
    }

    /// Fetch an object as `(owner, meta_ct, blob_ct, deleted)`.
    pub fn get_blob(&self, file_id: &str) -> Result<Option<StoredBlob>, StoreError> {
        let conn = self.lock();
        Ok(conn
            .query_row(
                "SELECT user_id, meta_ct, blob_ct, deleted FROM files WHERE file_id = ?1",
                params![file_id],
                |r| {
                    let deleted: i64 = r.get(3)?;
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, deleted != 0))
                },
            )
            .optional()?)
    }

    /// Tombstone an object (keeps the opaque id advertised as `deleted`, drops the ciphertext body).
    pub fn delete_blob(&self, file_id: &str) -> Result<(), StoreError> {
        self.lock().execute(
            "UPDATE files SET deleted = 1, meta_ct = X'', blob_ct = X'', size = 0 WHERE file_id = ?1",
            params![file_id],
        )?;
        Ok(())
    }

    /// The owner's changes with `seq > since` — opaque ids, sizes, version-vector summaries only.
    pub fn list_changes(&self, user_id: &str, since: i64) -> Result<Vec<Change>, StoreError> {
        let conn = self.lock();
        let mut st = conn.prepare(
            "SELECT file_id, vv_summary, size, deleted FROM files
             WHERE user_id = ?1 AND seq > ?2 ORDER BY seq ASC",
        )?;
        let rows = st.query_map(params![user_id, since], |r| {
            let size: i64 = r.get(2)?;
            let deleted: i64 = r.get(3)?;
            Ok(Change {
                file_id: r.get(0)?,
                vv_summary: r.get(1)?,
                size: size as u64,
                deleted: deleted != 0,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Every persisted object, decoded to `BlobRecord` — the raw-store inspector backing the 03-15
    /// ciphertext-canary audit (threat T-03-03-1 / T-03-09-2).
    pub fn all_blobs(&self) -> Result<Vec<BlobRecord>, StoreError> {
        let conn = self.lock();
        let mut st = conn.prepare(
            "SELECT file_id, meta_ct, blob_ct, size, vv_summary FROM files ORDER BY seq ASC",
        )?;
        let rows = st.query_map([], |r| {
            let size: i64 = r.get(3)?;
            Ok(BlobRecord {
                file_id: r.get(0)?,
                meta_ct: r.get(1)?,
                blob_ct: r.get(2)?,
                size: size as u64,
                vv_summary: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::new(Connection::open_in_memory().expect("in-memory conn")).expect("schema")
    }

    #[test]
    fn create_user_rejects_duplicate_username() {
        let s = store();
        s.create_user("u1", "ada", "$argon2id$dummy").unwrap();
        assert!(matches!(
            s.create_user("u2", "ada", "$argon2id$dummy2"),
            Err(StoreError::DuplicateUser)
        ));
        let (id, phc) = s.user_by_username("ada").unwrap().unwrap();
        assert_eq!(id, "u1");
        assert_eq!(phc, "$argon2id$dummy");
    }

    #[test]
    fn token_round_trips_and_revokes() {
        let s = store();
        s.create_user("u1", "ada", "$phc").unwrap();
        s.insert_token("tok-abc", "u1", 123).unwrap();
        assert_eq!(s.user_for_token("tok-abc").unwrap().as_deref(), Some("u1"));
        s.revoke_token("tok-abc").unwrap();
        assert_eq!(s.user_for_token("tok-abc").unwrap(), None);
    }

    #[test]
    fn put_get_and_owner_scoping() {
        let s = store();
        s.put_blob("f1", "alice", &[1, 2, 3], &[4, 5, 6], &[]).unwrap();
        assert_eq!(s.blob_owner("f1").unwrap().as_deref(), Some("alice"));
        assert_eq!(s.blob_owner("missing").unwrap(), None);
        let (owner, meta, blob, deleted) = s.get_blob("f1").unwrap().unwrap();
        assert_eq!(owner, "alice");
        assert_eq!(meta, vec![1, 2, 3]);
        assert_eq!(blob, vec![4, 5, 6]);
        assert!(!deleted);
    }

    #[test]
    fn delete_tombstones_and_changes_feed_advances() {
        let s = store();
        s.put_blob("f1", "alice", &[9], &[8, 8], &[7]).unwrap();
        let first = s.list_changes("alice", 0).unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].size, 2);
        assert!(!first[0].deleted);

        s.delete_blob("f1").unwrap();
        let (_, _, _, deleted) = s.get_blob("f1").unwrap().unwrap();
        assert!(deleted);

        // Bob sees none of alice's changes (per-owner isolation at the store layer).
        assert!(s.list_changes("bob", 0).unwrap().is_empty());
    }

    #[test]
    fn all_blobs_returns_exactly_persisted_ciphertext() {
        let s = store();
        s.put_blob("f1", "alice", &[10, 20], &[30, 40, 50], &[1]).unwrap();
        let dump = s.all_blobs().unwrap();
        assert_eq!(dump.len(), 1);
        assert_eq!(dump[0].meta_ct, vec![10, 20]);
        assert_eq!(dump[0].blob_ct, vec![30, 40, 50]);
        assert_eq!(dump[0].size, 3);
    }
}
