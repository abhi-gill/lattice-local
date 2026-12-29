use crate::policy;
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

const SCHEMA_VERSION: i64 = 1;

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error("history database is from a newer version")]
    UnsupportedVersion,
    #[error("snapshot not found")]
    NotFound,
    #[error("snapshot is corrupt")]
    Corrupt,
    #[error("history storage error")]
    Storage,
}

impl From<rusqlite::Error> for HistoryError {
    fn from(_: rusqlite::Error) -> Self {
        HistoryError::Storage
    }
}
impl From<std::io::Error> for HistoryError {
    fn from(_: std::io::Error) -> Self {
        HistoryError::Storage
    }
}

pub type Result<T> = std::result::Result<T, HistoryError>;

pub trait Clock: Send + Sync {
    fn now_ms(&self) -> i64;
}

pub struct SystemClock;
impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }
}

/// Test clock, cheap to clone and advance.
#[derive(Clone, Default)]
pub struct FixedClock(Arc<AtomicI64>);
impl FixedClock {
    pub fn new(ms: i64) -> Self {
        Self(Arc::new(AtomicI64::new(ms)))
    }
    pub fn set(&self, ms: i64) {
        self.0.store(ms, Ordering::SeqCst);
    }
    pub fn advance(&self, ms: i64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}
impl Clock for FixedClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryEntry {
    pub id: i64,
    pub ts: i64,
    pub size: i64,
    pub sha256: String,
}

pub struct HistoryStore {
    conn: Connection,
    clock: Box<dyn Clock>,
}

/// Counts only: never content, paths or hashes.
impl std::fmt::Debug for HistoryStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n: i64 = self.conn.query_row("SELECT COUNT(*) FROM snapshots", [], |r| r.get(0)).unwrap_or(-1);
        f.debug_struct("HistoryStore").field("snapshots", &n).finish()
    }
}

fn sha_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn gzip(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut e = GzEncoder::new(Vec::new(), Compression::default());
    e.write_all(bytes)?;
    Ok(e.finish()?)
}

#[cfg(unix)]
fn create_private(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
    // An existing file may have looser bits; tighten.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}
#[cfg(not(unix))]
fn create_private(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new().create(true).append(true).open(path).map(|_| ())
}

impl HistoryStore {
    pub fn open(path: &Path, clock: Box<dyn Clock>) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        create_private(path)?;
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "DELETE")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if ver > SCHEMA_VERSION {
            return Err(HistoryError::UnsupportedVersion);
        }
        if ver < SCHEMA_VERSION {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS snapshots(
                   id INTEGER PRIMARY KEY,
                   vault_id TEXT NOT NULL,
                   path TEXT NOT NULL,
                   ts INTEGER NOT NULL,
                   sha256 TEXT NOT NULL,
                   size INTEGER NOT NULL,
                   blob BLOB NOT NULL);
                 CREATE INDEX IF NOT EXISTS snapshots_by_path ON snapshots(vault_id, path, ts);
                 PRAGMA user_version = 1;",
            )?;
        }
        let store = Self { conn, clock };
        store.sweep()?;
        Ok(store)
    }

    fn latest(&self, vault_id: &str, path: &str) -> Result<Option<(i64, String)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT ts, sha256 FROM snapshots WHERE vault_id=?1 AND path=?2 ORDER BY ts DESC, id DESC LIMIT 1",
                params![vault_id, path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    fn store(&self, vault_id: &str, path: &str, content: &str, throttle: bool) -> Result<bool> {
        if !policy::eligible_path(path) || content.len() > policy::MAX_BYTES {
            return Ok(false);
        }
        let now = self.clock.now_ms();
        let sha = sha_hex(content.as_bytes());
        let latest = self.latest(vault_id, path)?;
        if let Some((ts, last_sha)) = &latest {
            if *last_sha == sha || (throttle && !policy::due(now, Some(*ts))) {
                return Ok(false);
            }
        }
        let blob = gzip(content.as_bytes())?;
        self.conn.execute(
            "INSERT INTO snapshots(vault_id, path, ts, sha256, size, blob) VALUES (?1,?2,?3,?4,?5,?6)",
            params![vault_id, path, now, sha, content.len() as i64, blob],
        )?;
        Ok(true)
    }

    /// Snapshot unless the newest one is identical or younger than 5 minutes.
    pub fn maybe_snapshot(&self, vault_id: &str, path: &str, content: &str) -> Result<bool> {
        self.store(vault_id, path, content, true)
    }

    /// Snapshot ignoring the cadence throttle (still dedupes identical consecutive content).
    pub fn snapshot_now(&self, vault_id: &str, path: &str, content: &str) -> Result<bool> {
        self.store(vault_id, path, content, false)
    }

    /// Newest first, at most 200.
    pub fn list(&self, vault_id: &str, path: &str) -> Result<Vec<HistoryEntry>> {
        let mut st = self.conn.prepare(
            "SELECT id, ts, size, sha256 FROM snapshots WHERE vault_id=?1 AND path=?2 ORDER BY ts DESC, id DESC LIMIT ?3",
        )?;
        let rows = st.query_map(params![vault_id, path, policy::MAX_LIST as i64], |r| {
            Ok(HistoryEntry { id: r.get(0)?, ts: r.get(1)?, size: r.get(2)?, sha256: r.get(3)? })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Byte-exact content of snapshot `id`, only if it belongs to `vault_id`.
    pub fn read(&self, vault_id: &str, id: i64) -> Result<String> {
        let blob: Vec<u8> = self
            .conn
            .query_row("SELECT blob FROM snapshots WHERE id=?1 AND vault_id=?2", params![id, vault_id], |r| r.get(0))
            .optional()?
            .ok_or(HistoryError::NotFound)?;
        let mut out = Vec::new();
        GzDecoder::new(blob.as_slice()).read_to_end(&mut out).map_err(|_| HistoryError::Corrupt)?;
        String::from_utf8(out).map_err(|_| HistoryError::Corrupt)
    }

    /// Delete snapshots older than 7 days; returns how many were removed.
    pub fn sweep(&self) -> Result<usize> {
        let cutoff = self.clock.now_ms() - policy::RETENTION_MS;
        Ok(self.conn.execute("DELETE FROM snapshots WHERE ts < ?1", params![cutoff])?)
    }

    /// Test hook for the corrupt-blob case.
    #[doc(hidden)]
    pub fn corrupt_for_test(&self, id: i64) -> Result<()> {
        self.conn.execute("UPDATE snapshots SET blob = X'0102' WHERE id=?1", params![id])?;
        Ok(())
    }
}
