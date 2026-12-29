//! Managed handle to the local file-recovery store (NAV-12). History is best effort: when the DB
//! cannot be opened it stays disabled for the session and note saving is never affected.
//! Nothing here logs paths, content or hashes.

use crate::error::AppError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use vault_history::{HistoryEntry, HistoryError, HistoryStore};

pub const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);
const DB_FILE: &str = "history.sqlite3";

#[derive(Default)]
pub struct HistoryState {
    store: Arc<Mutex<Option<HistoryStore>>>,
    disabled_warned: AtomicBool,
    /// Dropping the sender stops the sweeper thread.
    stop: Mutex<Option<mpsc::Sender<()>>>,
}

impl HistoryState {
    /// Open `<dir>/history.sqlite3`; on failure history stays disabled for the session.
    pub fn open_in(&self, dir: &std::path::Path) {
        match HistoryStore::open(&dir.join(DB_FILE), Box::new(vault_history::SystemClock)) {
            Ok(store) => self.install(store),
            Err(_) => tracing::warn!("file history unavailable; continuing without it"),
        }
    }

    pub fn install(&self, store: HistoryStore) {
        *self.store.lock().unwrap_or_else(|p| p.into_inner()) = Some(store);
    }

    pub fn is_enabled(&self) -> bool {
        self.store.lock().unwrap_or_else(|p| p.into_inner()).is_some()
    }

    /// Stoppable hourly retention sweep. Calling again replaces the previous sweeper.
    pub fn start_sweeper(&self, every: Duration) {
        let (tx, rx) = mpsc::channel::<()>();
        let store = self.store.clone();
        std::thread::spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(every) {
                if let Some(s) = store.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
                    let _ = s.sweep();
                }
            }
        });
        *self.stop.lock().unwrap_or_else(|p| p.into_inner()) = Some(tx);
    }

    /// Best-effort throttled snapshot. Every failure is swallowed: a save must never fail because of history.
    pub fn maybe_snapshot(&self, vault_id: &str, path: &str, content: &str) -> bool {
        match self.store.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            Some(s) => s.maybe_snapshot(vault_id, path, content).unwrap_or(false),
            None => {
                if !self.disabled_warned.swap(true, Ordering::Relaxed) {
                    tracing::debug!("file history disabled; snapshot skipped");
                }
                false
            }
        }
    }

    pub fn snapshot_now(&self, vault_id: &str, path: &str, content: &str) -> Result<bool, AppError> {
        match self.store.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            Some(s) => s.snapshot_now(vault_id, path, content).map_err(map_err),
            None => Ok(false),
        }
    }

    pub fn list(&self, vault_id: &str, path: &str) -> Result<Vec<HistoryEntry>, AppError> {
        match self.store.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            Some(s) => s.list(vault_id, path).map_err(map_err),
            None => Ok(vec![]),
        }
    }

    pub fn read(&self, vault_id: &str, id: i64) -> Result<String, AppError> {
        match self.store.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            Some(s) => s.read(vault_id, id).map_err(map_err),
            None => Err(AppError::Invalid("history unavailable")),
        }
    }
}

/// Canonical forward-slash history key for a vault path (so `./a.md` and `a.md` share history).
pub fn key(vp: &vault_fs::VaultPath) -> String {
    vp.as_path().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

fn map_err(e: HistoryError) -> AppError {
    match e {
        HistoryError::NotFound => AppError::Invalid("snapshot not found"),
        HistoryError::Corrupt => AppError::Invalid("snapshot is unreadable"),
        _ => AppError::Invalid("history unavailable"),
    }
}
