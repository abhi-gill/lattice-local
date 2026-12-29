//! `history_list` / `history_read` / `history_snapshot`: local file recovery (NAV-12).
//! Note content, paths and hashes are never logged on this path.

use crate::error::AppError;
use crate::history_state::HistoryState;
use crate::kv::vault_id;
use crate::state::VaultState;
use tauri::State;
use vault_fs::VaultPath;
use vault_history::HistoryEntry;

/// Snapshots of `path` for the open vault, newest first (max 200).
#[tauri::command]
pub fn history_list(path: String, vault: State<'_, VaultState>, history: State<'_, HistoryState>) -> Result<Vec<HistoryEntry>, AppError> {
    let root = vault.get()?;
    let vp = VaultPath::parse(&path)?;
    vault_fs::check_allowed(&vp, vault_fs::Access::Read)?;
    history.list(&vault_id(&root), &crate::history_state::key(&vp))
}

/// Exact text of snapshot `id`, only if it belongs to the open vault.
#[tauri::command]
pub fn history_read(id: i64, vault: State<'_, VaultState>, history: State<'_, HistoryState>) -> Result<String, AppError> {
    let root = vault.get()?;
    history.read(&vault_id(&root), id)
}

/// Snapshot the CURRENT on-disk content of `path` ignoring the 5 minute throttle (used before a restore).
#[tauri::command]
pub fn history_snapshot(path: String, vault: State<'_, VaultState>, history: State<'_, HistoryState>) -> Result<bool, AppError> {
    let root = vault.get()?;
    let vp = VaultPath::parse(&path)?;
    let current = vault_fs::read_note(&root, &vp)?;
    history.snapshot_now(&vault_id(&root), &crate::history_state::key(&vp), &current.text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::WriteLogState;
    use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
    use tauri::webview::InvokeRequest;
    use tauri::{ipc::{CallbackFn, InvokeBody}, Manager, WebviewWindowBuilder};
    use vault_fs::VaultRoot;
    use vault_history::{FixedClock, HistoryStore};

    const FIVE_MIN: i64 = 5 * 60 * 1000;

    struct Rig {
        app: tauri::App<tauri::test::MockRuntime>,
        clock: FixedClock,
        dir: tempfile::TempDir,
        _data: tempfile::TempDir,
    }

    fn build(hs: HistoryState, dir: &tempfile::TempDir) -> tauri::App<tauri::test::MockRuntime> {
        let app = mock_builder()
            .manage(VaultState::default())
            .manage(WriteLogState::default())
            .manage(crate::index_state::IndexState::default())
            .manage(hs)
            .invoke_handler(tauri::generate_handler![
                super::history_list,
                super::history_read,
                super::history_snapshot,
                crate::commands::vault::vault_write,
                crate::commands::vault::vault_read
            ])
            .build(mock_context(noop_assets()))
            .unwrap();
        app.state::<VaultState>().set(VaultRoot::new(dir.path()).unwrap());
        app
    }

    fn rig(initial: &[u8]) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("n.md"), initial).unwrap();
        let data = tempfile::tempdir().unwrap();
        let clock = FixedClock::new(1_000_000_000_000);
        let hs = HistoryState::default();
        hs.install(HistoryStore::open(&data.path().join("h.sqlite3"), Box::new(clock.clone())).unwrap());
        Rig { app: build(hs, &dir), clock, dir, _data: data }
    }

    fn call(app: &tauri::App<tauri::test::MockRuntime>, cmd: &str, body: serde_json::Value) -> Result<serde_json::Value, serde_json::Value> {
        let wv = app.get_webview_window("main").unwrap_or_else(|| WebviewWindowBuilder::new(app, "main", Default::default()).build().unwrap());
        get_ipc_response(
            &wv,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: InvokeBody::Json(body),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|b| b.deserialize::<serde_json::Value>().unwrap())
    }

    fn write(r: &Rig, text: &str) {
        let sha = call(&r.app, "vault_read", serde_json::json!({"path": "n.md"})).unwrap()["sha256"].as_str().unwrap().to_string();
        let w = call(&r.app, "vault_write", serde_json::json!({"path": "n.md", "text": text, "baseSha256": sha}));
        assert!(w.is_ok());
    }

    fn list(r: &Rig) -> Vec<serde_json::Value> {
        call(&r.app, "history_list", serde_json::json!({"path": "n.md"})).unwrap().as_array().unwrap().clone()
    }

    #[test]
    fn history_two_writes_within_five_minutes_yield_one_snapshot_of_previous_content() {
        let r = rig(b"v0");
        write(&r, "v1");
        r.clock.advance(FIVE_MIN - 1);
        write(&r, "v2");
        let l = list(&r);
        assert_eq!(l.len(), 1);
        let got = call(&r.app, "history_read", serde_json::json!({"id": l[0]["id"]})).unwrap();
        assert_eq!(got, serde_json::json!("v0"));
        assert_eq!(l[0]["size"], 2);
        assert!(l[0]["ts"].is_i64() && l[0]["sha256"].is_string());
    }

    #[test]
    fn history_write_after_five_minutes_yields_second_snapshot() {
        let r = rig(b"v0");
        write(&r, "v1");
        r.clock.advance(FIVE_MIN);
        write(&r, "v2");
        let l = list(&r);
        assert_eq!(l.len(), 2);
        let newest = call(&r.app, "history_read", serde_json::json!({"id": l[0]["id"]})).unwrap();
        assert_eq!(newest, serde_json::json!("v1"));
    }

    #[test]
    fn history_restore_readback_is_byte_exact_including_bom_and_crlf() {
        let original = "\u{feff}a\r\nb \u{1F600}\r\n";
        let r = rig(original.as_bytes());
        write(&r, "changed");
        let l = list(&r);
        let back = call(&r.app, "history_read", serde_json::json!({"id": l[0]["id"]})).unwrap();
        assert_eq!(back.as_str().unwrap().as_bytes(), original.as_bytes());
    }

    #[test]
    fn history_snapshot_command_ignores_throttle_and_captures_current_disk_content() {
        let r = rig(b"v0");
        write(&r, "v1");
        let s = call(&r.app, "history_snapshot", serde_json::json!({"path": "n.md"})).unwrap();
        assert_eq!(s, serde_json::json!(true));
        let l = list(&r);
        assert_eq!(l.len(), 2);
        assert_eq!(call(&r.app, "history_read", serde_json::json!({"id": l[0]["id"]})).unwrap(), serde_json::json!("v1"));
        // identical consecutive content is deduped
        assert_eq!(call(&r.app, "history_snapshot", serde_json::json!({"path": "n.md"})).unwrap(), serde_json::json!(false));
    }

    #[test]
    fn history_unopenable_db_never_fails_vault_write() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("n.md"), b"v0").unwrap();
        // the "data dir" is a regular file, so the DB cannot be created
        let blocker = tempfile::NamedTempFile::new().unwrap();
        let hs = HistoryState::default();
        hs.open_in(blocker.path());
        assert!(!hs.is_enabled());
        let r = Rig { app: build(hs, &dir), clock: FixedClock::new(0), dir, _data: tempfile::tempdir().unwrap() };
        write(&r, "v1");
        assert_eq!(std::fs::read(r.dir.path().join("n.md")).unwrap(), b"v1");
        assert!(list(&r).is_empty());
        assert_eq!(call(&r.app, "history_snapshot", serde_json::json!({"path": "n.md"})).unwrap(), serde_json::json!(false));
        assert!(call(&r.app, "history_read", serde_json::json!({"id": 1})).is_err());
    }

    #[test]
    fn history_read_is_scoped_to_the_open_vault() {
        let r = rig(b"v0");
        write(&r, "v1");
        let id = list(&r)[0]["id"].clone();
        let other = tempfile::tempdir().unwrap();
        r.app.state::<VaultState>().set(VaultRoot::new(other.path()).unwrap());
        let e = call(&r.app, "history_read", serde_json::json!({"id": id})).unwrap_err();
        assert_eq!(e, serde_json::json!("invalid argument: snapshot not found"));
        assert!(list(&r).is_empty());
    }

    #[test]
    fn history_commands_require_a_vault_and_reject_bad_paths() {
        let r = rig(b"v0");
        for p in ["../x.md", ".env", ".git/config"] {
            assert!(call(&r.app, "history_list", serde_json::json!({"path": p})).is_err());
            assert!(call(&r.app, "history_snapshot", serde_json::json!({"path": p})).is_err());
        }
        *r.app.state::<VaultState>().0.lock().unwrap() = None;
        let e = call(&r.app, "history_list", serde_json::json!({"path": "n.md"})).unwrap_err();
        assert_eq!(e, serde_json::json!("no vault is open"));
    }

    #[test]
    fn history_non_note_files_are_not_snapshotted() {
        let r = rig(b"v0");
        std::fs::write(r.dir.path().join("t.txt"), b"a").unwrap();
        let sha = vault_fs::hex_sha256(b"a");
        call(&r.app, "vault_write", serde_json::json!({"path": "t.txt", "text": "b", "baseSha256": sha})).unwrap();
        assert!(call(&r.app, "history_list", serde_json::json!({"path": "t.txt"})).unwrap().as_array().unwrap().is_empty());
    }

    #[test]
    fn history_external_modifications_are_snapshotted_and_bounded() {
        use crate::events::{ChangeKind, FileChange, FileChangedBatch};
        let r = rig(b"external version");
        for i in 0..25 {
            std::fs::write(r.dir.path().join(format!("f{i}.md")), format!("c{i}")).unwrap();
        }
        let mut changes = vec![FileChange { path: "n.md".into(), kind: ChangeKind::Modified, from: None }];
        changes.push(FileChange { path: "a.txt".into(), kind: ChangeKind::Modified, from: None });
        for i in 0..25 {
            changes.push(FileChange { path: format!("f{i}.md"), kind: ChangeKind::Modified, from: None });
        }
        let root = r.app.state::<VaultState>().get().unwrap();
        crate::watcher::snapshot_external(r.app.handle(), &root, &FileChangedBatch { changes, overflow: false });
        let l = list(&r);
        assert_eq!(l.len(), 1);
        assert_eq!(call(&r.app, "history_read", serde_json::json!({"id": l[0]["id"]})).unwrap(), serde_json::json!("external version"));
        let id = crate::kv::vault_id(&root);
        let hs = r.app.state::<HistoryState>();
        let taken = (0..25).filter(|i| !hs.list(&id, &format!("f{i}.md")).unwrap().is_empty()).count();
        assert_eq!(taken, crate::watcher::MAX_HISTORY_PER_BATCH - 1);
    }

    #[test]
    fn history_sweeper_removes_expired_rows() {
        let data = tempfile::tempdir().unwrap();
        let clock = FixedClock::new(1_000_000_000_000);
        let hs = HistoryState::default();
        hs.install(HistoryStore::open(&data.path().join("h.sqlite3"), Box::new(clock.clone())).unwrap());
        hs.maybe_snapshot("v", "a.md", "x");
        clock.advance(8 * 24 * 60 * 60 * 1000);
        hs.start_sweeper(std::time::Duration::from_millis(20));
        let t = std::time::Instant::now();
        while !hs.list("v", "a.md").unwrap().is_empty() {
            assert!(t.elapsed() < std::time::Duration::from_secs(5), "sweeper did not run");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
