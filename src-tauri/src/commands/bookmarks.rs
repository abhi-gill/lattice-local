use crate::bookmarks::BookmarksStore;
use crate::error::AppError;
use crate::state::VaultState;
use tauri::State;

/// Stored bookmarks JSON for the open vault (default `{"items":[]}`); lives in app-data, not the vault.
#[tauri::command]
pub fn bookmarks_load(vault: State<'_, VaultState>, store: State<'_, BookmarksStore>) -> Result<String, AppError> {
    store.load(&vault.get()?)
}

/// Validates then atomically stores the bookmarks JSON for the open vault.
#[tauri::command]
pub fn bookmarks_save(json: String, vault: State<'_, VaultState>, store: State<'_, BookmarksStore>) -> Result<(), AppError> {
    store.save(&vault.get()?, &json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
    use tauri::webview::InvokeRequest;
    use tauri::{ipc::{CallbackFn, InvokeBody}, Manager, WebviewWindowBuilder};
    use vault_fs::VaultRoot;

    fn app(data: &std::path::Path) -> tauri::App<tauri::test::MockRuntime> {
        mock_builder()
            .manage(VaultState::default())
            .manage(BookmarksStore::new(data))
            .invoke_handler(tauri::generate_handler![bookmarks_load, bookmarks_save])
            .build(mock_context(noop_assets()))
            .unwrap()
    }

    fn call(wv: &tauri::WebviewWindow<tauri::test::MockRuntime>, cmd: &str, body: serde_json::Value) -> Result<serde_json::Value, serde_json::Value> {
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

    #[test]
    fn bookmarks_commands_require_open_vault() {
        let d = tempfile::tempdir().unwrap();
        let a = app(d.path());
        let wv = WebviewWindowBuilder::new(&a, "main", Default::default()).build().unwrap();
        assert_eq!(call(&wv, "bookmarks_load", serde_json::json!({})).unwrap_err(), serde_json::json!("no vault is open"));
        assert_eq!(call(&wv, "bookmarks_save", serde_json::json!({"json": "{\"items\":[]}"})).unwrap_err(), serde_json::json!("no vault is open"));
    }

    #[test]
    fn bookmarks_commands_roundtrip_and_reject_invalid() {
        let d = tempfile::tempdir().unwrap();
        let v = tempfile::tempdir().unwrap();
        let a = app(d.path());
        a.state::<VaultState>().set(VaultRoot::new(v.path()).unwrap());
        let wv = WebviewWindowBuilder::new(&a, "main", Default::default()).build().unwrap();
        assert_eq!(call(&wv, "bookmarks_load", serde_json::json!({})).unwrap(), serde_json::json!("{\"items\":[]}"));
        let j = r#"{"items":[{"type":"file","path":"a.md","k":1}]}"#;
        call(&wv, "bookmarks_save", serde_json::json!({ "json": j })).unwrap();
        assert_eq!(call(&wv, "bookmarks_load", serde_json::json!({})).unwrap(), serde_json::json!(j));
        let e = call(&wv, "bookmarks_save", serde_json::json!({"json": "{\"items\":[{\"type\":\"file\",\"path\":\"../x\"}]}"})).unwrap_err();
        assert_eq!(e, serde_json::json!("invalid argument: invalid bookmarks data"));
        assert_eq!(call(&wv, "bookmarks_load", serde_json::json!({})).unwrap(), serde_json::json!(j));
    }
}
