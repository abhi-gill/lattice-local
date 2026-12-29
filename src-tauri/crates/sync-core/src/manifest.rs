//! The app-private SQLite manifest — the single local source of path/VV truth (D-06, 03-RESEARCH
//! Pattern 5). It maps `file_id <-> rel_path <-> version-vector <-> content_hash <-> synced_hash`
//! and never leaves the Rust core, so a plaintext path exists only in app-private storage.
//!
//! It is modeled on `vault-history`'s in-tree `rusqlite` (bundled) store: a `PRAGMA user_version`
//! migration, no logging, counts-only `Debug`. `synced_hash` is the per-file "last sync-applied base"
//! (blake3 hex) that closes the self-trigger loop (Pattern 4): a disk hash equal to `synced_hash` is
//! a prior sync-apply, never a fresh local edit.

use crate::error::SyncError;
use crate::types::{ContentHash, DeviceId, FileId};
use crate::vv::VersionVector;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;

const SCHEMA_VERSION: i64 = 1;

// Local persistence faults map to the sanitized `Storage` code — never the raw DB/serde message,
// which could embed a plaintext path.
impl From<rusqlite::Error> for SyncError {
    fn from(_: rusqlite::Error) -> Self {
        SyncError::Storage
    }
}
impl From<serde_json::Error> for SyncError {
    fn from(_: serde_json::Error) -> Self {
        SyncError::Storage
    }
}

/// One manifest row: the local truth for a single logical file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestEntry {
    /// Stable opaque id (uuid v4), assigned once at creation; survives renames (D-06).
    pub file_id: FileId,
    /// Vault-relative, forward-slash path. Plaintext, local-only.
    pub rel_path: String,
    /// Per-device version vector for this file (D-14).
    pub vv: VersionVector,
    /// Current on-disk content hash (blake3 hex), `None` before the first observation.
    pub content_hash: Option<ContentHash>,
    /// Last sync-applied base (blake3 hex): change-detect treats a disk hash equal to this as an
    /// echo of our own sync write, NOT a fresh local edit (Pattern 4, closes the loop).
    pub synced_hash: Option<ContentHash>,
    /// Tombstone flag (deletes sync as tombstones; body lands with the delete path, not this plan).
    pub deleted: bool,
}

/// App-private SQLite manifest. Open on-disk (app data dir) or in-memory (tests).
pub struct Manifest {
    conn: Connection,
}

/// Counts only — never paths, hashes or ids (this crate must not leak the manifest into any log).
impl std::fmt::Debug for Manifest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n: i64 = self.conn.query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0)).unwrap_or(-1);
        f.debug_struct("Manifest").field("files", &n).finish()
    }
}

impl Manifest {
    /// Open (and migrate) the manifest at `path`, creating parent dirs as needed.
    pub fn open(path: &Path) -> Result<Self, SyncError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|_| SyncError::Storage)?;
        }
        Self::from_conn(Connection::open(path)?)
    }

    /// An in-memory manifest, for tests and ephemeral use.
    pub fn open_in_memory() -> Result<Self, SyncError> {
        Self::from_conn(Connection::open_in_memory()?)
    }

    fn from_conn(conn: Connection) -> Result<Self, SyncError> {
        conn.pragma_update(None, "journal_mode", "DELETE")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if ver < SCHEMA_VERSION {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS files(
                   file_id TEXT PRIMARY KEY,
                   rel_path TEXT NOT NULL,
                   vv_json TEXT NOT NULL,
                   content_hash TEXT,
                   synced_hash TEXT,
                   deleted INTEGER NOT NULL DEFAULT 0);
                 CREATE UNIQUE INDEX IF NOT EXISTS files_by_path ON files(rel_path);
                 CREATE TABLE IF NOT EXISTS device(device_id TEXT NOT NULL);
                 PRAGMA user_version = 1;",
            )?;
        }
        Ok(Self { conn })
    }

    /// Insert or fully replace the row for `entry.file_id`.
    pub fn upsert(&self, entry: &ManifestEntry) -> Result<(), SyncError> {
        let vv_json = serde_json::to_string(&entry.vv)?;
        self.conn.execute(
            "INSERT INTO files(file_id, rel_path, vv_json, content_hash, synced_hash, deleted)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(file_id) DO UPDATE SET
               rel_path=excluded.rel_path, vv_json=excluded.vv_json,
               content_hash=excluded.content_hash, synced_hash=excluded.synced_hash,
               deleted=excluded.deleted",
            params![
                entry.file_id.as_str(),
                entry.rel_path,
                vv_json,
                entry.content_hash.as_ref().map(|h| h.as_str()),
                entry.synced_hash.as_ref().map(|h| h.as_str()),
                entry.deleted as i64,
            ],
        )?;
        Ok(())
    }

    /// Row for a vault-relative path, if present.
    pub fn by_path(&self, rel_path: &str) -> Result<Option<ManifestEntry>, SyncError> {
        self.query_one("SELECT file_id, rel_path, vv_json, content_hash, synced_hash, deleted FROM files WHERE rel_path=?1", params![rel_path])
    }

    /// Row for a `file_id`, if present.
    pub fn by_file_id(&self, file_id: &FileId) -> Result<Option<ManifestEntry>, SyncError> {
        self.query_one("SELECT file_id, rel_path, vv_json, content_hash, synced_hash, deleted FROM files WHERE file_id=?1", params![file_id.as_str()])
    }

    /// Every row (deterministic order by path), for a full-vault scan/reconcile.
    pub fn all(&self) -> Result<Vec<ManifestEntry>, SyncError> {
        let mut st = self.conn.prepare(
            "SELECT file_id, rel_path, vv_json, content_hash, synced_hash, deleted FROM files ORDER BY rel_path",
        )?;
        let rows = st.query_map([], Self::map_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r??);
        }
        Ok(out)
    }

    /// Set the per-file sync-applied base (blake3 hex). Called right after a fast-forward or a
    /// successful push so the next change-detect does not re-fire (Pattern 4).
    pub fn set_synced_hash(&self, file_id: &FileId, hash: &str) -> Result<(), SyncError> {
        let n = self.conn.execute(
            "UPDATE files SET synced_hash=?2 WHERE file_id=?1",
            params![file_id.as_str(), hash],
        )?;
        if n == 0 {
            return Err(SyncError::Storage);
        }
        Ok(())
    }

    /// Meta-only rename (D-06): the `file_id` is stable, only the path moves. No content touched.
    pub fn rename(&self, file_id: &FileId, new_path: &str) -> Result<(), SyncError> {
        let n = self.conn.execute(
            "UPDATE files SET rel_path=?2 WHERE file_id=?1",
            params![file_id.as_str(), new_path],
        )?;
        if n == 0 {
            return Err(SyncError::Storage);
        }
        Ok(())
    }

    /// Persist this vault's stable `DeviceId` (the version-vector key). Single-row table.
    pub fn set_device(&self, device: &DeviceId) -> Result<(), SyncError> {
        self.conn.execute("DELETE FROM device", [])?;
        self.conn.execute("INSERT INTO device(device_id) VALUES (?1)", params![device.as_str()])?;
        Ok(())
    }

    /// The stored `DeviceId`, if one was set.
    pub fn device(&self) -> Result<Option<DeviceId>, SyncError> {
        let id: Option<String> = self
            .conn
            .query_row("SELECT device_id FROM device LIMIT 1", [], |r| r.get(0))
            .optional()?;
        Ok(id.map(DeviceId::new))
    }

    fn query_one(&self, sql: &str, p: &[&dyn rusqlite::ToSql]) -> Result<Option<ManifestEntry>, SyncError> {
        self.conn.query_row(sql, p, Self::map_row).optional()?.transpose()
    }

    fn map_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<ManifestEntry, SyncError>> {
        let file_id: String = row.get(0)?;
        let rel_path: String = row.get(1)?;
        let vv_json: String = row.get(2)?;
        let content_hash: Option<String> = row.get(3)?;
        let synced_hash: Option<String> = row.get(4)?;
        let deleted: i64 = row.get(5)?;
        // VV deserialization failure is a corrupt manifest, surfaced as Storage (not a row error).
        Ok((|| {
            let vv: VersionVector = serde_json::from_str(&vv_json)?;
            Ok(ManifestEntry {
                file_id: FileId::new(file_id),
                rel_path,
                vv,
                content_hash: content_hash.map(ContentHash::new),
                synced_hash: synced_hash.map(ContentHash::new),
                deleted: deleted != 0,
            })
        })())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(s: &str) -> DeviceId {
        DeviceId::new(s)
    }

    fn entry(path: &str) -> ManifestEntry {
        let mut vv = VersionVector::new();
        vv.bump(&dev("device-a"));
        ManifestEntry {
            file_id: FileId::new(format!("fid-{path}")),
            rel_path: path.to_string(),
            vv,
            content_hash: Some(ContentHash::new("blake3-content")),
            synced_hash: None,
            deleted: false,
        }
    }

    #[test]
    fn round_trips_an_entry_by_path_and_file_id() {
        let m = Manifest::open_in_memory().unwrap();
        let e = entry("Notes/Welcome.md");
        m.upsert(&e).unwrap();

        assert_eq!(m.by_path("Notes/Welcome.md").unwrap().as_ref(), Some(&e));
        assert_eq!(m.by_file_id(&e.file_id).unwrap().as_ref(), Some(&e));
        assert_eq!(m.by_path("nope.md").unwrap(), None);
    }

    #[test]
    fn upsert_replaces_in_place() {
        let m = Manifest::open_in_memory().unwrap();
        let mut e = entry("a.md");
        m.upsert(&e).unwrap();
        e.content_hash = Some(ContentHash::new("blake3-v2"));
        e.vv.bump(&dev("device-a"));
        m.upsert(&e).unwrap();
        assert_eq!(m.all().unwrap().len(), 1);
        assert_eq!(m.by_file_id(&e.file_id).unwrap().unwrap(), e);
    }

    #[test]
    fn set_synced_hash_updates_only_that_file() {
        let m = Manifest::open_in_memory().unwrap();
        let e = entry("a.md");
        m.upsert(&e).unwrap();
        m.set_synced_hash(&e.file_id, "blake3-synced").unwrap();
        let got = m.by_file_id(&e.file_id).unwrap().unwrap();
        assert_eq!(got.synced_hash, Some(ContentHash::new("blake3-synced")));
        // content_hash is untouched.
        assert_eq!(got.content_hash, Some(ContentHash::new("blake3-content")));
    }

    #[test]
    fn rename_moves_the_path_but_keeps_file_id_and_vv() {
        let m = Manifest::open_in_memory().unwrap();
        let e = entry("old/Name.md");
        m.upsert(&e).unwrap();
        m.rename(&e.file_id, "new/Name.md").unwrap();

        assert_eq!(m.by_path("old/Name.md").unwrap(), None);
        let moved = m.by_path("new/Name.md").unwrap().unwrap();
        assert_eq!(moved.file_id, e.file_id, "file_id is stable across rename (D-06)");
        assert_eq!(moved.vv, e.vv, "VV untouched by a meta-only rename");
    }

    #[test]
    fn set_synced_hash_on_unknown_file_errors() {
        let m = Manifest::open_in_memory().unwrap();
        assert_eq!(m.set_synced_hash(&FileId::new("ghost"), "x"), Err(SyncError::Storage));
    }

    #[test]
    fn device_round_trips() {
        let m = Manifest::open_in_memory().unwrap();
        assert_eq!(m.device().unwrap(), None);
        let d = DeviceId::generate();
        m.set_device(&d).unwrap();
        assert_eq!(m.device().unwrap(), Some(d));
    }

    #[test]
    fn survives_reopen_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("manifest.sqlite3");
        let e = entry("a.md");
        {
            let m = Manifest::open(&path).unwrap();
            m.upsert(&e).unwrap();
        }
        let m2 = Manifest::open(&path).unwrap();
        assert_eq!(m2.by_file_id(&e.file_id).unwrap().unwrap(), e);
    }
}
