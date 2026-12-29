use crate::error::AppError;
use crate::index_state::spawn_scan;
use crate::state::{TrashState, VaultState, WatcherState, WriteLogState};
use crate::kv::{KvStore, LAST_VAULT_KEY};
use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime, State};
use tauri_plugin_dialog::DialogExt;
use vault_fs::{EntryKind, VaultPath, VaultRoot};

#[derive(Debug, Serialize)]
pub struct VaultEntry {
    pub path: String,
    pub kind: EntryKind,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteRead {
    pub text: String,
    pub sha256: String,
    pub eol: vault_fs::Eol,
    pub bom: bool,
    pub final_newline: bool,
}

#[derive(Debug, Serialize)]
pub struct WriteResult {
    pub sha256: String,
    pub wrote: bool,
}

#[derive(Debug, Serialize)]
pub struct CreateResult {
    pub sha256: String,
}

/// Native folder picker, Rust-only: the webview never supplies a vault root (D-07).
#[tauri::command]
pub async fn vault_open_dialog(app: AppHandle) -> Result<Option<String>, AppError> {
    let handle = app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || handle.dialog().file().blocking_pick_folder())
        .await
        .map_err(|e| AppError::Io(std::io::Error::other(e.to_string())))?;
    let Some(fp) = picked else { return Ok(None) };
    let path = fp.into_path().map_err(|e| AppError::Io(std::io::Error::other(e.to_string())))?;
    let root = VaultRoot::new(&path)?;
    vault_fs::sweep_temp_files(&root)?;
    let display = activate(&app, root);
    // Rust-recorded only: the webview can never choose what vault_reopen_last opens.
    if let Err(e) = app.state::<KvStore>().set_internal(LAST_VAULT_KEY, &display) {
        let _ = e;
        tracing::warn!("could not record last vault");
    }
    Ok(Some(display))
}

#[derive(Debug, Serialize)]
pub struct VaultInfo {
    pub id: String,
    pub name: String,
}

/// Stable identity of the open vault: first 16 hex of sha256(canonical root path).
#[tauri::command]
pub fn vault_info(state: State<'_, VaultState>) -> Result<VaultInfo, AppError> {
    let root = state.get()?;
    let p = root.path();
    let id = crate::kv::vault_id(&root);
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(VaultInfo { id, name })
}

/// Reopens the vault recorded by `vault_open_dialog`; takes no path. Null if it is gone.
#[tauri::command]
pub fn vault_reopen_last<R: Runtime>(app: AppHandle<R>) -> Result<Option<String>, AppError> {
    let Some(last) = app.state::<KvStore>().get_internal(LAST_VAULT_KEY) else { return Ok(None) };
    let Ok(root) = VaultRoot::new(&last) else { return Ok(None) };
    vault_fs::sweep_temp_files(&root)?;
    Ok(Some(activate(&app, root)))
}

/// Make `root` the open vault: record it, and (re)start the watcher on it.
fn activate<R: Runtime>(app: &AppHandle<R>, root: VaultRoot) -> String {
    let display = root.path().display().to_string();
    app.state::<VaultState>().set(root.clone());
    let root_for_index = root.clone();
    let log = app.state::<WriteLogState>().0.clone();
    let watcher_state = app.state::<WatcherState>();
    // Drop the previous watcher first so it stops before the new one starts.
    *watcher_state.0.lock().unwrap_or_else(|p| p.into_inner()) = None;
    match crate::watcher::start(app.clone(), root, log) {
        Ok(w) => *watcher_state.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(w),
        Err(_) => tracing::warn!("vault watcher failed to start"),
    }
    // Scan off the UI thread; the explorer and editor are usable before `index:ready`.
    spawn_scan(app, root_for_index, true);
    display
}

#[tauri::command]
pub fn vault_list(state: State<'_, VaultState>) -> Result<Vec<VaultEntry>, AppError> {
    let root = state.get()?;
    Ok(vault_fs::list(&root)?.into_iter().map(|e| VaultEntry { path: e.path, kind: e.kind }).collect())
}

#[tauri::command]
pub fn vault_read(path: String, state: State<'_, VaultState>) -> Result<NoteRead, AppError> {
    let root = state.get()?;
    let n = vault_fs::read_note(&root, &VaultPath::parse(&path)?)?;
    Ok(NoteRead { text: n.text, sha256: n.sha256, eol: n.eol, bom: n.bom, final_newline: n.final_newline })
}

#[tauri::command]
pub fn vault_write<R: Runtime>(
    path: String,
    text: String,
    base_sha256: String,
    app: AppHandle<R>,
    state: State<'_, VaultState>,
    write_log: State<'_, WriteLogState>,
) -> Result<WriteResult, AppError> {
    let root = state.get()?;
    let vp = VaultPath::parse(&path)?;
    // The PREVIOUS content (BOM included) is what history keeps; read it before the overwrite.
    // Best effort: any failure here only means no snapshot, never a failed save.
    let previous = if vault_history::policy::eligible_path(&path) { vault_fs::read_note(&root, &vp).ok().map(|n| n.text) } else { None };
    let r = vault_fs::write_note_verbatim(&root, &vp, &text, &base_sha256)?;
    if r.wrote {
        if let (Some(prev), Some(h)) = (previous, app.try_state::<crate::history_state::HistoryState>()) {
            h.maybe_snapshot(&crate::kv::vault_id(&root), &crate::history_state::key(&vp), &prev);
        }
        write_log.0.record(&path, &r.sha256);
        crate::index_state::notify(&app, &root, &[(None, Some(path.clone()))]);
    }
    Ok(WriteResult { sha256: r.sha256, wrote: r.wrote })
}

#[tauri::command]
pub fn vault_tree(state: State<'_, VaultState>) -> Result<Vec<vault_fs::TreeEntry>, AppError> {
    let root = state.get()?;
    Ok(vault_fs::tree(&root)?)
}

#[tauri::command]
pub fn vault_create<R: Runtime>(
    path: String,
    text: String,
    app: AppHandle<R>,
    state: State<'_, VaultState>,
    write_log: State<'_, WriteLogState>,
) -> Result<CreateResult, AppError> {
    let root = state.get()?;
    vault_fs::create_note(&root, &VaultPath::parse(&path)?, &text)?;
    let sha256 = vault_fs::hex_sha256(text.as_bytes());
    write_log.0.record(&path, &sha256);
    crate::index_state::notify(&app, &root, &[(None, Some(path.clone()))]);
    Ok(CreateResult { sha256 })
}

#[tauri::command]
pub fn vault_mkdir(path: String, state: State<'_, VaultState>) -> Result<(), AppError> {
    let root = state.get()?;
    Ok(vault_fs::create_dir(&root, &VaultPath::parse(&path)?)?)
}

#[tauri::command]
pub fn vault_rename<R: Runtime>(
    from: String,
    to: String,
    app: AppHandle<R>,
    state: State<'_, VaultState>,
) -> Result<(), AppError> {
    let root = state.get()?;
    let (f, t) = (VaultPath::parse(&from)?, VaultPath::parse(&to)?);
    vault_fs::rename_entry(&root, &f, &t)?;
    crate::index_state::notify(&app, &root, &[(Some(from), Some(to))]);
    Ok(())
}

#[tauri::command]
pub fn vault_trash<R: Runtime>(
    path: String,
    app: AppHandle<R>,
    state: State<'_, VaultState>,
    trash: State<'_, TrashState>,
) -> Result<(), AppError> {
    let root = state.get()?;
    vault_fs::trash_entry(&root, &VaultPath::parse(&path)?, &*trash.0)?;
    crate::index_state::notify(&app, &root, &[(Some(path), None)]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
    use tauri::webview::InvokeRequest;
    use tauri::{ipc::CallbackFn, ipc::InvokeBody, WebviewWindowBuilder};

    fn app() -> tauri::App<tauri::test::MockRuntime> {
        mock_builder()
            .manage(VaultState::default())
            .manage(WriteLogState::default())
            .manage(WatcherState::default())
            .manage(crate::index_state::IndexState::default())
            .manage(KvStore::open(std::env::temp_dir().join(format!("lattice-test-kv-{}-{:?}", std::process::id(), std::thread::current().id()))).unwrap())
            .manage(TrashState(std::sync::Arc::new(vault_fs::DirTrasher::new(
                std::env::temp_dir().join(format!("lattice-test-trash-{}", std::process::id())),
            ))))
            .invoke_handler(tauri::generate_handler![
                vault_list,
                vault_read,
                vault_write,
                vault_tree,
                vault_create,
                vault_mkdir,
                vault_rename,
                vault_trash,
                vault_info,
                vault_reopen_last,
                crate::commands::kv::app_state_get,
                crate::commands::kv::app_state_set
            ])
            .build(mock_context(noop_assets()))
            .unwrap()
    }

    fn call(
        wv: &tauri::WebviewWindow<tauri::test::MockRuntime>,
        cmd: &str,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, serde_json::Value> {
        get_ipc_response(
            wv,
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

    fn setup(content: &[u8]) -> (tempfile::TempDir, tauri::App<tauri::test::MockRuntime>) {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("n.md"), content).unwrap();
        let a = app();
        a.state::<VaultState>().set(VaultRoot::new(d.path()).unwrap());
        (d, a)
    }

    #[test]
    fn read_without_vault_errors() {
        let a = app();
        let wv = WebviewWindowBuilder::new(&a, "main", Default::default()).build().unwrap();
        let r = call(&wv, "vault_read", serde_json::json!({"path": "n.md"}));
        assert_eq!(r.unwrap_err(), serde_json::json!("no vault is open"));
    }

    #[test]
    fn read_returns_verbatim_and_metadata() {
        let (_d, a) = setup(b"a\r\nb\r\n");
        let wv = WebviewWindowBuilder::new(&a, "main", Default::default()).build().unwrap();
        let v = call(&wv, "vault_read", serde_json::json!({"path": "n.md"})).unwrap();
        assert_eq!(v["text"], "a\r\nb\r\n");
        assert_eq!(v["eol"], "crlf");
        assert_eq!(v["bom"], false);
        assert_eq!(v["finalNewline"], true);
        assert!(v["sha256"].is_string());
    }

    #[test]
    fn write_round_trip() {
        let (d, a) = setup(b"one\r\n");
        let wv = WebviewWindowBuilder::new(&a, "main", Default::default()).build().unwrap();
        let sha = call(&wv, "vault_read", serde_json::json!({"path": "n.md"})).unwrap()["sha256"]
            .as_str()
            .unwrap()
            .to_string();
        let same = call(&wv, "vault_write", serde_json::json!({"path": "n.md", "text": "one\r\n", "baseSha256": sha})).unwrap();
        assert_eq!(same["wrote"], false);
        let diff = call(&wv, "vault_write", serde_json::json!({"path": "n.md", "text": "two\r\nx", "baseSha256": sha})).unwrap();
        assert_eq!(diff["wrote"], true);
        assert_eq!(std::fs::read(d.path().join("n.md")).unwrap(), b"two\r\nx");
        let stale = call(&wv, "vault_write", serde_json::json!({"path": "n.md", "text": "zzz", "baseSha256": sha}));
        assert!(stale.unwrap_err().as_str().unwrap().contains("changed on disk"));
    }

    #[test]
    fn read_escape_rejected() {
        let (_d, a) = setup(b"x");
        let wv = WebviewWindowBuilder::new(&a, "main", Default::default()).build().unwrap();
        let r = call(&wv, "vault_read", serde_json::json!({"path": "../escape"}));
        assert_eq!(r.unwrap_err(), serde_json::json!("path escapes vault"));
    }

    fn wv_of(a: &tauri::App<tauri::test::MockRuntime>) -> tauri::WebviewWindow<tauri::test::MockRuntime> {
        WebviewWindowBuilder::new(a, "main", Default::default()).build().unwrap()
    }

    #[test]
    fn tree_shape_is_camel_case() {
        let (d, a) = setup(b"x");
        std::fs::create_dir(d.path().join("sub")).unwrap();
        let wv = wv_of(&a);
        let v = call(&wv, "vault_tree", serde_json::json!({})).unwrap();
        let arr = v.as_array().unwrap();
        assert!(arr.iter().any(|e| e["path"] == "sub" && e["isDir"] == true));
        let n = arr.iter().find(|e| e["path"] == "n.md").unwrap();
        assert_eq!(n["isDir"], false);
        assert!(n["mtimeMs"].is_number() && n["size"] == 1);
    }

    #[test]
    fn read_env_denied() {
        let (d, a) = setup(b"x");
        std::fs::write(d.path().join(".env"), b"S=1").unwrap();
        let wv = wv_of(&a);
        let r = call(&wv, "vault_read", serde_json::json!({"path": ".env"}));
        assert_eq!(r.unwrap_err(), serde_json::json!("path is not accessible"));
    }

    #[test]
    fn read_git_denied() {
        let (d, a) = setup(b"x");
        std::fs::create_dir(d.path().join(".git")).unwrap();
        std::fs::write(d.path().join(".git/config"), b"c").unwrap();
        let wv = wv_of(&a);
        let r = call(&wv, "vault_read", serde_json::json!({"path": ".git/config"}));
        assert_eq!(r.unwrap_err(), serde_json::json!("path is not accessible"));
    }

    #[test]
    fn create_ok_exists_and_traversal() {
        let (d, a) = setup(b"x");
        let wv = wv_of(&a);
        let v = call(&wv, "vault_create", serde_json::json!({"path": "new.md", "text": "hi"})).unwrap();
        assert_eq!(v["sha256"], vault_fs::hex_sha256(b"hi"));
        assert_eq!(std::fs::read(d.path().join("new.md")).unwrap(), b"hi");
        let e = call(&wv, "vault_create", serde_json::json!({"path": "new.md", "text": "z"}));
        assert_eq!(e.unwrap_err(), serde_json::json!("target already exists"));
        let t = call(&wv, "vault_create", serde_json::json!({"path": "../x.md", "text": "z"}));
        assert_eq!(t.unwrap_err(), serde_json::json!("path escapes vault"));
    }

    #[test]
    fn mkdir_rename_trash() {
        let (d, a) = setup(b"x");
        let wv = wv_of(&a);
        call(&wv, "vault_mkdir", serde_json::json!({"path": "folder"})).unwrap();
        assert!(d.path().join("folder").is_dir());
        call(&wv, "vault_rename", serde_json::json!({"from": "n.md", "to": "folder/m.md"})).unwrap();
        assert!(d.path().join("folder/m.md").is_file() && !d.path().join("n.md").exists());
        let esc = call(&wv, "vault_rename", serde_json::json!({"from": "folder/m.md", "to": "../m.md"}));
        assert_eq!(esc.unwrap_err(), serde_json::json!("path escapes vault"));
        call(&wv, "vault_trash", serde_json::json!({"path": "folder/m.md"})).unwrap();
        assert!(!d.path().join("folder/m.md").exists());
    }

    #[test]
    fn write_records_write_log() {
        let (_d, a) = setup(b"one");
        let wv = wv_of(&a);
        let sha = call(&wv, "vault_read", serde_json::json!({"path": "n.md"})).unwrap()["sha256"]
            .as_str()
            .unwrap()
            .to_string();
        let w = call(&wv, "vault_write", serde_json::json!({"path": "n.md", "text": "two", "baseSha256": sha})).unwrap();
        let new_sha = w["sha256"].as_str().unwrap();
        assert!(a.state::<WriteLogState>().0.matches("n.md", new_sha));
    }

    #[test]
    fn vault_info_without_vault_errors_and_id_is_stable() {
        let a = app();
        let wv = wv_of(&a);
        assert_eq!(call(&wv, "vault_info", serde_json::json!({})).unwrap_err(), serde_json::json!("no vault is open"));
        let d = tempfile::tempdir().unwrap();
        a.state::<VaultState>().set(VaultRoot::new(d.path()).unwrap());
        let v1 = call(&wv, "vault_info", serde_json::json!({})).unwrap();
        let v2 = call(&wv, "vault_info", serde_json::json!({})).unwrap();
        assert_eq!(v1, v2);
        assert_eq!(v1["id"].as_str().unwrap().len(), 16);
        assert_eq!(v1["name"], d.path().file_name().unwrap().to_string_lossy().as_ref());
    }

    #[test]
    fn reopen_last_missing_folder_is_null_and_existing_opens() {
        let a = app();
        let wv = wv_of(&a);
        let kv = a.state::<KvStore>();
        assert_eq!(call(&wv, "vault_reopen_last", serde_json::json!({})).unwrap(), serde_json::Value::Null);
        kv.set_internal(LAST_VAULT_KEY, "/definitely/not/here/xyz").unwrap();
        assert_eq!(call(&wv, "vault_reopen_last", serde_json::json!({})).unwrap(), serde_json::Value::Null);
        let d = tempfile::tempdir().unwrap();
        kv.set_internal(LAST_VAULT_KEY, &d.path().display().to_string()).unwrap();
        let r = call(&wv, "vault_reopen_last", serde_json::json!({})).unwrap();
        assert!(r.is_string());
        assert!(a.state::<VaultState>().get().is_ok());
    }

    #[test]
    fn app_state_commands_validate_and_cannot_touch_reserved_keys() {
        let a = app();
        let wv = wv_of(&a);
        call(&wv, "app_state_set", serde_json::json!({"key": "explorer:collapsed:abc", "value": "[1]"})).unwrap();
        let g = call(&wv, "app_state_get", serde_json::json!({"key": "explorer:collapsed:abc"})).unwrap();
        assert_eq!(g, serde_json::json!("[1]"));
        assert!(call(&wv, "app_state_set", serde_json::json!({"key": "_last_vault", "value": "/etc"})).is_err());
        assert!(call(&wv, "app_state_get", serde_json::json!({"key": "_last_vault"})).is_err());
        assert!(call(&wv, "app_state_set", serde_json::json!({"key": "BAD", "value": "x"})).is_err());
    }

    #[test]
    fn write_create_trash_commands_emit_seq_numbered_index_changed() {
        use tauri::Listener;
        let (d, a) = setup(b"[[other]]");
        std::fs::write(d.path().join("other.md"), b"o").unwrap();
        let root = a.state::<VaultState>().get().unwrap();
        let st = a.state::<crate::index_state::IndexState>().inner().clone();
        let g = st.begin_scan(true);
        st.finish_scan(&root, g, Some(vault_index::Index::from_scan(&root).unwrap()));
        let wv = wv_of(&a);
        let (tx, rx) = std::sync::mpsc::channel::<serde_json::Value>();
        wv.listen(crate::events::INDEX_CHANGED, move |e| {
            let _ = tx.send(serde_json::from_str(e.payload()).unwrap());
        });
        let sha = call(&wv, "vault_read", serde_json::json!({"path": "n.md"})).unwrap()["sha256"].as_str().unwrap().to_string();
        call(&wv, "vault_write", serde_json::json!({"path": "n.md", "text": "[[other]] [[nope]]", "baseSha256": sha})).unwrap();
        call(&wv, "vault_create", serde_json::json!({"path": "new.md", "text": "hi"})).unwrap();
        call(&wv, "vault_trash", serde_json::json!({"path": "other.md"})).unwrap();
        let ev: Vec<_> = (0..3).map(|_| rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap()).collect();
        assert_eq!(ev.iter().map(|e| e["seq"].as_u64().unwrap()).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(ev[0]["unresolved"]["n.md"]["nope"], 1);
        assert_eq!(ev[2]["removes"], serde_json::json!(["other.md"]));
        // unchanged content is not a write: no event
        let sha2 = call(&wv, "vault_read", serde_json::json!({"path": "n.md"})).unwrap()["sha256"].as_str().unwrap().to_string();
        call(&wv, "vault_write", serde_json::json!({"path": "n.md", "text": "[[other]] [[nope]]", "baseSha256": sha2})).unwrap();
        assert!(rx.recv_timeout(std::time::Duration::from_millis(200)).is_err());
    }
}
