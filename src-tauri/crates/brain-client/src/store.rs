//! Per-brain SQLite store (plan 04-07): cache + durable outbox in `<app-data>/brains/<id>/brain.db`.
//!
//! Brain identity is the FILE: each brain has its own database, so a missing WHERE clause cannot
//! leak one brain's data into another (D-05). `meta.brain_id` is asserted on every open.
//! The outbox holds note text in plaintext at rest (file 0600, dir 0700). Neither content nor
//! queries are ever logged or placed in error messages.

use crate::id::BrainId;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const SCHEMA_VERSION: i64 = 3;
const DEFAULT_CACHE_CAP: i64 = 50 * 1024 * 1024;
const MAX_VALUE_BYTES: usize = 5 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("brain database belongs to a different brain")]
    WrongBrain,
    #[error("brain database is from a newer version")]
    UnsupportedVersion,
    #[error("brain store path escapes the app data directory")]
    BadPath,
    #[error("brain storage error")]
    Storage,
}

impl From<rusqlite::Error> for StoreError {
    fn from(_: rusqlite::Error) -> Self {
        StoreError::Storage
    }
}
impl From<std::io::Error> for StoreError {
    fn from(_: std::io::Error) -> Self {
        StoreError::Storage
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheHit {
    pub value: Vec<u8>,
    pub fetched_at: i64,
    pub expired: bool,
}

pub struct BrainStore {
    conn: Mutex<Connection>,
    cache_cap: i64,
}

/// Never prints data.
impl std::fmt::Debug for BrainStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrainStore").finish_non_exhaustive()
    }
}

fn now_s() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(unix)]
fn make_private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}
#[cfg(not(unix))]
fn make_private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)
}

#[cfg(unix)]
fn create_private(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}
#[cfg(not(unix))]
fn create_private(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new().create(true).append(true).open(path).map(|_| ())
}

/// Directory for a brain: `<app_data>/brains/<id>`. The id is a validated `BrainId`; the result
/// is additionally checked to sit inside the canonical `<app_data>/brains`.
fn dir_for(app_data: &Path, id: &BrainId, create: bool) -> Result<PathBuf> {
    let brains = app_data.join("brains");
    if create {
        make_private_dir(&brains)?;
    } else if !brains.exists() {
        return Ok(brains.join(id.as_str()));
    }
    let canon_brains = brains.canonicalize()?;
    // NEGATIVE CONTROL (neg_shared_cache): every brain resolves to one shared directory.
    #[cfg(feature = "neg_shared_cache")]
    let dir = canon_brains.join("shared");
    #[cfg(not(feature = "neg_shared_cache"))]
    let dir = canon_brains.join(id.as_str());
    if create {
        make_private_dir(&dir)?;
    }
    let check = if dir.exists() { dir.canonicalize()? } else { dir.clone() };
    if check.parent() != Some(canon_brains.as_path()) {
        return Err(StoreError::BadPath);
    }
    Ok(dir)
}

fn canonical_json(v: &serde_json::Value, out: &mut String) {
    use serde_json::Value;
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_default());
                out.push(':');
                canonical_json(&m[k], out);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical_json(x, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// `sha256(slot || canonical_json(args))`, hex. Brain identity is NOT part of the key (it is the file).
pub fn cache_key(slot: &str, args: &serde_json::Value) -> String {
    let mut s = String::new();
    canonical_json(args, &mut s);
    let mut h = Sha256::new();
    h.update(slot.as_bytes());
    h.update(s.as_bytes());
    hex(&h.finalize())
}

/// The dashboard cache (LCC-30): counts, names, states and times only, never a secret or page text
/// (`dash.rs` writes it through an allow-list). `dash_section` holds the last good snapshot of each
/// section; `dash_point` the fetched series, pruned to 90 days.
const DASH_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS dash_section(
        name TEXT PRIMARY KEY, state TEXT NOT NULL, read_at INTEGER, value_json TEXT, error TEXT);
    CREATE TABLE IF NOT EXISTS dash_point(
        metric TEXT NOT NULL, ts INTEGER NOT NULL, value REAL NOT NULL, PRIMARY KEY(metric, ts));";

fn migrate(conn: &Connection, id: &BrainId, endpoint_fp: &str) -> Result<()> {
    conn.execute_batch(
        "BEGIN;
         CREATE TABLE meta(brain_id TEXT NOT NULL, created_at INTEGER NOT NULL, endpoint_fp TEXT NOT NULL);
         CREATE TABLE cache(key TEXT PRIMARY KEY, kind TEXT NOT NULL, value BLOB NOT NULL,
                            fetched_at INTEGER NOT NULL, ttl_s INTEGER, bytes INTEGER NOT NULL);
         CREATE TABLE outbox(id INTEGER PRIMARY KEY, client_request_id TEXT NOT NULL UNIQUE,
                             tool TEXT NOT NULL, args_json TEXT NOT NULL, endpoint_fp TEXT NOT NULL,
                             state TEXT NOT NULL CHECK(state IN ('pending','sending','sent','failed','uncertain','held','blocked_auth')),
                             attempts INTEGER NOT NULL DEFAULT 0, next_attempt_at INTEGER,
                             last_error TEXT, created_at INTEGER NOT NULL, sent_at INTEGER,
                             idempotent INTEGER NOT NULL DEFAULT 0);
         CREATE INDEX outbox_state ON outbox(state);",
    )?;
    conn.execute_batch(DASH_SCHEMA)?;
    conn.execute(
        "INSERT INTO meta(brain_id, created_at, endpoint_fp) VALUES(?1, ?2, ?3)",
        params![id.as_str(), now_s(), endpoint_fp],
    )?;
    conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"))?;
    Ok(())
}

impl BrainStore {
    pub fn open(app_data: &Path, id: &BrainId, endpoint_fp: &str) -> Result<Self> {
        let dir = dir_for(app_data, id, true)?;
        let path = dir.join("brain.db");
        let existed = path.metadata().map(|m| m.len() > 0).unwrap_or(false);
        if !existed {
            create_private(&path)?;
        }
        let conn = Connection::open(&path)?;
        // the dashboard refresh and the connection's own writes may touch this file together
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if ver > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedVersion);
        }
        if ver == 0 {
            conn.pragma_update(None, "journal_mode", "DELETE")?;
            migrate(&conn, id, endpoint_fp)?;
        } else {
            // Identity check happens before anything is written.
            let stored: Option<String> =
                conn.query_row("SELECT brain_id FROM meta LIMIT 1", [], |r| r.get(0)).optional()?;
            // NEGATIVE CONTROL (neg_shared_cache): the identity check is skipped.
            if cfg!(not(feature = "neg_shared_cache")) && stored.as_deref() != Some(id.as_str()) {
                return Err(StoreError::WrongBrain);
            }
            conn.pragma_update(None, "journal_mode", "DELETE")?;
            if ver < 2 {
                // v1 -> v2: whether the queued call carries a tool-declared idempotency key.
                conn.execute_batch(
                    "BEGIN;
                     ALTER TABLE outbox ADD COLUMN idempotent INTEGER NOT NULL DEFAULT 0;
                     PRAGMA user_version = 2;
                     COMMIT;",
                )?;
            }
            if ver < 3 {
                // v2 -> v3: the dashboard cache.
                conn.execute_batch(&format!("BEGIN; {DASH_SCHEMA} PRAGMA user_version = 3; COMMIT;"))?;
            }
        }
        Ok(Self { conn: Mutex::new(conn), cache_cap: DEFAULT_CACHE_CAP })
    }

    /// Test hook: lower the total cache cap.
    pub fn with_cache_cap(mut self, bytes: i64) -> Self {
        self.cache_cap = bytes;
        self
    }

    /// Removes the brain's whole directory. A missing directory is Ok.
    pub fn delete_dir(app_data: &Path, id: &BrainId) -> Result<()> {
        let dir = dir_for(app_data, id, false)?;
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Path of the database file for a brain (inside `<app_data>/brains`).
    pub fn path_for(app_data: &Path, id: &BrainId) -> Result<PathBuf> {
        Ok(dir_for(app_data, id, false)?.join("brain.db"))
    }

    fn conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        self.conn.lock().map_err(|_| StoreError::Storage)
    }

    pub fn meta_endpoint_fp(&self) -> Result<String> {
        Ok(self.conn()?.query_row("SELECT endpoint_fp FROM meta LIMIT 1", [], |r| r.get(0))?)
    }

    pub fn set_endpoint_fp(&self, fp: &str) -> Result<()> {
        self.conn()?.execute("UPDATE meta SET endpoint_fp = ?1", params![fp])?;
        Ok(())
    }

    /// Marks `held` every pending/failed/blocked_auth row whose endpoint fingerprint differs.
    pub fn outbox_hold_mismatched(&self, current_fp: &str) -> Result<usize> {
        Ok(self.conn()?.execute(
            "UPDATE outbox SET state='held' WHERE state IN ('pending','failed','blocked_auth') AND endpoint_fp <> ?1",
            params![current_fp],
        )?)
    }

    /// Test/maintenance access to the raw connection (schema checks, seeding).
    pub fn with_conn<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        let c = self.conn()?;
        Ok(f(&c)?)
    }

    /// Stores a read result. Callers MUST pass `cacheable=false` for results carrying a degraded
    /// notice or `isError` (Pitfall 8), and MUST NEVER cache `remember` results.
    /// Returns Ok(false) when nothing was stored.
    pub fn cache_put(&self, key: &str, kind: &str, value: &[u8], ttl_s: Option<i64>, cacheable: bool) -> Result<bool> {
        if !cacheable || value.len() > MAX_VALUE_BYTES || value.len() as i64 > self.cache_cap {
            return Ok(false);
        }
        let conn = self.conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO cache(key, kind, value, fetched_at, ttl_s, bytes) VALUES(?1,?2,?3,?4,?5,?6)",
            params![key, kind, value, now_s(), ttl_s, value.len() as i64],
        )?;
        loop {
            let total: i64 = conn.query_row("SELECT COALESCE(SUM(bytes),0) FROM cache", [], |r| r.get(0))?;
            if total <= self.cache_cap {
                break;
            }
            let n = conn.execute(
                "DELETE FROM cache WHERE key = (SELECT key FROM cache WHERE key <> ?1 ORDER BY fetched_at ASC, rowid ASC LIMIT 1)",
                params![key],
            )?;
            if n == 0 {
                break;
            }
        }
        Ok(true)
    }

    /// Returns the entry even when expired (flagged), so the offline path can serve it as stale.
    pub fn cache_get(&self, key: &str, now: i64) -> Result<Option<CacheHit>> {
        let conn = self.conn()?;
        let row: Option<(Vec<u8>, i64, Option<i64>)> = conn
            .query_row("SELECT value, fetched_at, ttl_s FROM cache WHERE key=?1", params![key], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        Ok(row.map(|(value, fetched_at, ttl)| CacheHit {
            expired: ttl.is_some_and(|t| now >= fetched_at.saturating_add(t)),
            value,
            fetched_at,
        }))
    }

    pub fn cache_clear(&self) -> Result<()> {
        self.conn()?.execute("DELETE FROM cache", [])?;
        Ok(())
    }

    pub fn cache_purge_kind(&self, kind: &str) -> Result<usize> {
        Ok(self.conn()?.execute("DELETE FROM cache WHERE kind=?1", params![kind])?)
    }
}
