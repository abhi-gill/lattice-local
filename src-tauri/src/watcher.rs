//! Vault watcher: notify-debouncer-full -> classified, coalesced, echo-free change batches.
//! Logging here is count-only; vault paths are never written to logs.

use crate::error::AppError;
use crate::events::{ChangeKind, FileChange, FileChangedBatch};
use notify::{
    event::{ModifyKind, RenameMode},
    EventKind, RecursiveMode,
};
use notify_debouncer_full::{new_debouncer, DebouncedEvent, Debouncer, RecommendedCache};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use vault_fs::{Access, VaultPath, VaultRoot, WriteLog};

pub const DEBOUNCE: Duration = Duration::from_millis(200);
pub const MAX_CHANGES: usize = 500;

/// Keeps the debouncer (and so the OS watch) alive; dropping it stops watching.
pub struct VaultWatcher {
    _debouncer: Debouncer<notify::RecommendedWatcher, RecommendedCache>,
}

/// Production entry: emits batches to the main window.
pub fn start<R: tauri::Runtime>(app: tauri::AppHandle<R>, root: VaultRoot, log: Arc<WriteLog>) -> Result<VaultWatcher, AppError> {
    let idx_root = root.clone();
    start_with(root, log, move |batch| {
        // Index first (one merged index:changed per batch), then the file-level batch.
        crate::index_state::on_watcher_batch(&app, &idx_root, &batch);
        snapshot_external(&app, &idx_root, &batch);
        if crate::events::emit_file_changed(&app, batch).is_err() {
            tracing::warn!("watcher: emit failed");
        }
    })
}

/// Max externally modified files snapshotted per batch.
pub const MAX_HISTORY_PER_BATCH: usize = 20;

/// External (non-self) modifications of md/canvas files feed file history so earlier versions stay
/// recoverable. Best effort and bounded; nothing is logged.
pub(crate) fn snapshot_external<R: tauri::Runtime>(app: &tauri::AppHandle<R>, root: &VaultRoot, batch: &FileChangedBatch) {
    use tauri::Manager;
    let Some(h) = app.try_state::<crate::history_state::HistoryState>() else { return };
    let id = crate::kv::vault_id(root);
    let max = vault_history::policy::MAX_BYTES as u64;
    for c in batch
        .changes
        .iter()
        .filter(|c| c.kind == ChangeKind::Modified && vault_history::policy::eligible_path(&c.path))
        .take(MAX_HISTORY_PER_BATCH)
    {
        let abs = root.path().join(&c.path);
        if std::fs::metadata(&abs).map(|m| m.len() > max).unwrap_or(true) {
            continue;
        }
        if let Some(text) = std::fs::read(&abs).ok().and_then(|b| String::from_utf8(b).ok()) {
            h.maybe_snapshot(&id, &c.path, &text);
        }
    }
}

/// Testable entry: `emit` receives each non-empty batch.
pub fn start_with(
    root: VaultRoot,
    log: Arc<WriteLog>,
    emit: impl Fn(FileChangedBatch) + Send + 'static,
) -> Result<VaultWatcher, AppError> {
    let watch_root = root.path().to_path_buf();
    let handler_root = watch_root.clone();
    let mut debouncer = new_debouncer(DEBOUNCE, None, move |res: notify_debouncer_full::DebounceEventResult| {
        let batch = match res {
            Ok(events) => classify(&events, &handler_root, &log),
            // Lost events: tell the webview to re-list rather than guess.
            Err(errs) => {
                tracing::warn!("watcher: {} notify errors", errs.len());
                FileChangedBatch { changes: vec![], overflow: true }
            }
        };
        if batch.overflow || !batch.changes.is_empty() {
            tracing::debug!("watcher: batch of {} (overflow={})", batch.changes.len(), batch.overflow);
            emit(batch);
        }
    })
    .map_err(notify_err)?;
    // Recursive; notify does not follow symlinked directories by default.
    debouncer.watch(&watch_root, RecursiveMode::Recursive).map_err(notify_err)?;
    Ok(VaultWatcher { _debouncer: debouncer })
}

fn notify_err(e: notify::Error) -> AppError {
    AppError::Io(std::io::Error::other(e.to_string()))
}

/// Vault-relative forward-slash path when the absolute path is inside `root` and allowed.
fn rel_allowed(root: &Path, abs: &Path) -> Option<String> {
    let rel = abs.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for c in rel.components() {
        match c {
            std::path::Component::Normal(s) => {
                let s = s.to_str()?;
                if s.starts_with('.') || s.starts_with(vault_fs::TEMP_PREFIX) {
                    return None;
                }
                parts.push(s.to_string());
            }
            _ => return None,
        }
    }
    if parts.is_empty() {
        return None;
    }
    let joined = parts.join("/");
    let vp = VaultPath::parse(&joined).ok()?;
    vault_fs::check_allowed(&vp, Access::Read).ok()?;
    Some(joined)
}

#[derive(Clone)]
struct Pending {
    kind: ChangeKind,
    from: Option<String>,
}

#[derive(Default)]
struct Acc {
    order: Vec<String>,
    map: HashMap<String, Pending>,
}

impl Acc {
    fn put(&mut self, path: String, kind: ChangeKind, from: Option<String>) {
        use ChangeKind::*;
        match self.map.get(&path).map(|p| p.kind) {
            None => {
                self.order.push(path.clone());
                self.map.insert(path, Pending { kind, from });
            }
            Some(old) => {
                let merged = match (old, kind) {
                    (Created, Deleted) => {
                        self.map.remove(&path);
                        self.order.retain(|p| p != &path);
                        return;
                    }
                    (Created, Modified) => Created,
                    (Modified, Deleted) => Deleted,
                    (Deleted, Created) => Modified,
                    (Renamed, Modified) => Renamed,
                    (_, k) => k,
                };
                let keep_from = if merged == Renamed && kind == Modified {
                    self.map.get(&path).and_then(|p| p.from.clone())
                } else {
                    from
                };
                self.map.insert(path, Pending { kind: merged, from: keep_from });
            }
        }
    }
}

/// Pure classification of one debounced window. No window or app handle required.
pub fn classify(events: &[DebouncedEvent], root: &Path, log: &WriteLog) -> FileChangedBatch {
    let mut acc = Acc::default();
    for ev in events {
        let paths = &ev.event.paths;
        match ev.event.kind {
            EventKind::Create(_) => {
                if let Some(p) = paths.first().and_then(|p| rel_allowed(root, p)) {
                    acc.put(p, ChangeKind::Created, None);
                }
            }
            EventKind::Remove(_) => {
                if let Some(p) = paths.first().and_then(|p| rel_allowed(root, p)) {
                    acc.put(p, ChangeKind::Deleted, None);
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) if paths.len() >= 2 => {
                let from = rel_allowed(root, &paths[0]);
                let to = rel_allowed(root, &paths[1]);
                match (from, to) {
                    (Some(f), Some(t)) => {
                        acc.map.remove(&f);
                        acc.order.retain(|p| p != &f);
                        acc.put(t, ChangeKind::Renamed, Some(f));
                    }
                    // Atomic-write temp renamed into place: a content change, not a rename.
                    (None, Some(t)) => acc.put(t, ChangeKind::Modified, None),
                    (Some(f), None) => acc.put(f, ChangeKind::Deleted, None),
                    (None, None) => {}
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                if let Some(p) = paths.first().and_then(|p| rel_allowed(root, p)) {
                    acc.put(p, ChangeKind::Deleted, None);
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                if let Some(p) = paths.first().and_then(|p| rel_allowed(root, p)) {
                    acc.put(p, ChangeKind::Created, None);
                }
            }
            EventKind::Modify(ModifyKind::Name(_)) => {
                if let Some(abs) = paths.first() {
                    if let Some(p) = rel_allowed(root, abs) {
                        let kind = if abs.exists() { ChangeKind::Created } else { ChangeKind::Deleted };
                        acc.put(p, kind, None);
                    }
                }
            }
            EventKind::Modify(ModifyKind::Metadata(_)) => {}
            EventKind::Modify(_) => {
                if let Some(p) = paths.first().and_then(|p| rel_allowed(root, p)) {
                    acc.put(p, ChangeKind::Modified, None);
                }
            }
            _ => {}
        }
        if acc.map.len() > MAX_CHANGES {
            return FileChangedBatch { changes: vec![], overflow: true };
        }
    }

    let mut changes = Vec::new();
    for path in acc.order {
        let Some(p) = acc.map.remove(&path) else { continue };
        if matches!(p.kind, ChangeKind::Created | ChangeKind::Modified) && log.has_entry(&path) {
            // Only paths we wrote recently are read and hashed; never the whole vault.
            if let Ok(bytes) = std::fs::read(root.join(&path)) {
                if log.matches(&path, &vault_fs::hex_sha256(&bytes)) {
                    continue;
                }
            }
        }
        changes.push(FileChange { path, kind: p.kind, from: p.from });
    }
    FileChangedBatch { changes, overflow: false }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{CreateKind, DataChange, ModifyKind, RemoveKind};
    use notify::Event;
    use std::sync::mpsc;
    use std::time::Instant;

    fn ev(kind: EventKind, paths: &[std::path::PathBuf]) -> DebouncedEvent {
        let mut e = Event::new(kind);
        for p in paths {
            e = e.add_path(p.clone());
        }
        DebouncedEvent::new(e, Instant::now())
    }
    fn modify(p: std::path::PathBuf) -> DebouncedEvent {
        ev(EventKind::Modify(ModifyKind::Data(DataChange::Content)), &[p])
    }
    fn create(p: std::path::PathBuf) -> DebouncedEvent {
        ev(EventKind::Create(CreateKind::File), &[p])
    }
    fn remove(p: std::path::PathBuf) -> DebouncedEvent {
        ev(EventKind::Remove(RemoveKind::File), &[p])
    }
    fn root() -> (tempfile::TempDir, std::path::PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let r = std::fs::canonicalize(d.path()).unwrap();
        (d, r)
    }

    #[test]
    fn classify_modified() {
        let (_d, r) = root();
        let b = classify(&[modify(r.join("a.md"))], &r, &WriteLog::new());
        assert_eq!(b.changes, vec![FileChange { path: "a.md".into(), kind: ChangeKind::Modified, from: None }]);
        assert!(!b.overflow);
    }

    #[test]
    fn classify_own_write_suppressed_but_foreign_content_passes() {
        let (_d, r) = root();
        std::fs::write(r.join("a.md"), "mine").unwrap();
        let log = WriteLog::new();
        log.record("a.md", &vault_fs::hex_sha256(b"mine"));
        assert!(classify(&[modify(r.join("a.md"))], &r, &log).changes.is_empty());
        std::fs::write(r.join("a.md"), "someone else").unwrap();
        assert_eq!(classify(&[modify(r.join("a.md"))], &r, &log).changes.len(), 1);
    }

    #[test]
    fn classify_create_delete_and_transient() {
        let (_d, r) = root();
        let b = classify(&[create(r.join("b.md")), remove(r.join("c.md"))], &r, &WriteLog::new());
        assert_eq!(b.changes[0].kind, ChangeKind::Created);
        assert_eq!(b.changes[1].kind, ChangeKind::Deleted);
        // created then deleted inside one window cancels out
        let b = classify(&[create(r.join("t.md")), remove(r.join("t.md"))], &r, &WriteLog::new());
        assert!(b.changes.is_empty());
    }

    #[test]
    fn classify_rename_pair() {
        let (_d, r) = root();
        let e = ev(
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            &[r.join("a.md"), r.join("c.md")],
        );
        let b = classify(&[e], &r, &WriteLog::new());
        assert_eq!(
            b.changes,
            vec![FileChange { path: "c.md".into(), kind: ChangeKind::Renamed, from: Some("a.md".into()) }]
        );
    }

    #[test]
    fn classify_ignores_denied_and_dot_and_temp() {
        let (_d, r) = root();
        let evs = [
            modify(r.join(".git/x")),
            modify(r.join(".env")),
            modify(r.join(".env.local")),
            modify(r.join(".obsidian/x")),
            create(r.join(format!("{}abc", vault_fs::TEMP_PREFIX))),
            modify(r.join("sub/.hidden/x.md")),
        ];
        let b = classify(&evs, &r, &WriteLog::new());
        assert!(b.changes.is_empty() && !b.overflow);
    }

    #[test]
    fn classify_temp_rename_into_place_is_modified_and_suppressed_when_ours() {
        let (_d, r) = root();
        std::fs::write(r.join("a.md"), "mine").unwrap();
        let e = ev(
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            &[r.join(format!("{}x", vault_fs::TEMP_PREFIX)), r.join("a.md")],
        );
        let log = WriteLog::new();
        let b = classify(std::slice::from_ref(&e), &r, &log);
        assert_eq!(b.changes[0].kind, ChangeKind::Modified);
        log.record("a.md", &vault_fs::hex_sha256(b"mine"));
        assert!(classify(&[e], &r, &log).changes.is_empty());
    }

    #[test]
    fn classify_coalesces_per_path() {
        let (_d, r) = root();
        let b = classify(
            &[create(r.join("n.md")), modify(r.join("n.md")), modify(r.join("n.md"))],
            &r,
            &WriteLog::new(),
        );
        assert_eq!(b.changes.len(), 1);
        assert_eq!(b.changes[0].kind, ChangeKind::Created);
    }

    #[test]
    fn classify_overflow_over_cap() {
        let (_d, r) = root();
        let evs: Vec<_> = (0..=MAX_CHANGES).map(|i| modify(r.join(format!("n{i}.md")))).collect();
        let b = classify(&evs, &r, &WriteLog::new());
        assert!(b.overflow && b.changes.is_empty());
        let evs: Vec<_> = (0..MAX_CHANGES).map(|i| modify(r.join(format!("n{i}.md")))).collect();
        let b = classify(&evs, &r, &WriteLog::new());
        assert!(!b.overflow && b.changes.len() == MAX_CHANGES);
    }

    fn wait_for(rx: &mpsc::Receiver<FileChangedBatch>, want: &str) -> Option<FileChangedBatch> {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if let Ok(b) = rx.recv_timeout(Duration::from_millis(100)) {
                if b.overflow || b.changes.iter().any(|c| c.path == want) {
                    return Some(b);
                }
            }
        }
        None
    }

    #[test]
    fn real_fs_external_modify_emits_and_own_write_does_not() {
        let (_d, r) = root();
        std::fs::write(r.join("a.md"), "one").unwrap();
        std::fs::write(r.join("other.md"), "o").unwrap();
        let log = Arc::new(WriteLog::new());
        let (tx, rx) = mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let _w = start_with(VaultRoot::new(&r).unwrap(), log.clone(), move |b| {
            let _ = tx.lock().unwrap().send(b);
        })
        .unwrap();
        std::thread::sleep(Duration::from_millis(500));

        // Our own atomic write, logged first: must not echo.
        let root = VaultRoot::new(&r).unwrap();
        let sha = vault_fs::hex_sha256(b"two");
        log.record("a.md", &sha);
        vault_fs::atomic_write(&r.join("a.md"), b"two").unwrap();
        let _ = &root;
        // External edit of another file: must arrive, and the batch must not contain a.md.
        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(r.join("other.md"), "changed").unwrap();
        let b = wait_for(&rx, "other.md").expect("external change should be emitted");
        assert!(!b.changes.iter().any(|c| c.path == "a.md"), "own write echoed: {b:?}");
        while let Ok(b) = rx.recv_timeout(Duration::from_millis(600)) {
            assert!(!b.changes.iter().any(|c| c.path == "a.md"), "own write echoed: {b:?}");
        }

        // External modify of a.md (different content) is reported.
        std::fs::write(r.join("a.md"), "external").unwrap();
        let b = wait_for(&rx, "a.md").expect("external modify of a.md should be emitted");
        assert!(b.changes.iter().any(|c| c.path == "a.md" && c.kind != ChangeKind::Deleted));
    }
}
