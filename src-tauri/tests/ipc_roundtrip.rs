//! IPC transport leg of the byte-stability harness: text crosses the mock IPC JSON boundary.
use lattice_lib::commands::vault;
use lattice_lib::state::{VaultState, WriteLogState};
use std::path::Path;
use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{ipc::CallbackFn, ipc::InvokeBody, Manager, WebviewWindowBuilder};
use vault_fs::VaultRoot;
use walkdir::WalkDir;

type Wv = tauri::WebviewWindow<tauri::test::MockRuntime>;

fn app(dir: &Path) -> tauri::App<tauri::test::MockRuntime> {
    let a = mock_builder()
        .manage(VaultState::default())
        .manage(WriteLogState::default())
        .manage(lattice_lib::index_state::IndexState::default())
        .invoke_handler(tauri::generate_handler![vault::vault_read, vault::vault_write])
        .build(mock_context(noop_assets()))
        .unwrap();
    a.state::<VaultState>().set(VaultRoot::new(dir).unwrap());
    a
}

fn call(wv: &Wv, cmd: &str, body: serde_json::Value) -> Result<serde_json::Value, serde_json::Value> {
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

fn corpus() -> tempfile::TempDir {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/synthetic-vault");
    let d = tempfile::tempdir().unwrap();
    for e in WalkDir::new(&src).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file()) {
        std::fs::copy(e.path(), d.path().join(e.path().strip_prefix(&src).unwrap())).unwrap();
    }
    d
}

#[test]
fn corpus_noop_write_over_ipc_is_byte_identical() {
    let d = corpus();
    let a = app(d.path());
    let wv = WebviewWindowBuilder::new(&a, "main", Default::default()).build().unwrap();
    let mut n = 0;
    for e in WalkDir::new(d.path()).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file()) {
        let name = e.file_name().to_string_lossy().into_owned();
        if name == "invalid-utf8.md" {
            continue;
        }
        let before = std::fs::read(e.path()).unwrap();
        let r = call(&wv, "vault_read", serde_json::json!({ "path": name })).unwrap();
        let w = call(
            &wv,
            "vault_write",
            serde_json::json!({ "path": name, "text": r["text"], "baseSha256": r["sha256"] }),
        )
        .unwrap();
        assert_eq!(w["wrote"], false, "{name}");
        assert_eq!(std::fs::read(e.path()).unwrap(), before, "{name}");
        n += 1;
    }
    assert!(n >= 15, "only {n} files exercised");
}

#[test]
fn crlf_and_bom_survive_changed_write() {
    let d = corpus();
    let a = app(d.path());
    let wv = WebviewWindowBuilder::new(&a, "main", Default::default()).build().unwrap();
    let r = call(&wv, "vault_read", serde_json::json!({ "path": "empty.md" })).unwrap();
    let text = "\u{FEFF}a\r\nb\r\n\tc";
    let w = call(&wv, "vault_write", serde_json::json!({ "path": "empty.md", "text": text, "baseSha256": r["sha256"] })).unwrap();
    assert_eq!(w["wrote"], true);
    assert_eq!(std::fs::read(d.path().join("empty.md")).unwrap(), text.as_bytes());
}

#[test]
fn invalid_utf8_read_errors_and_file_untouched() {
    let d = corpus();
    let a = app(d.path());
    let wv = WebviewWindowBuilder::new(&a, "main", Default::default()).build().unwrap();
    let before = std::fs::read(d.path().join("invalid-utf8.md")).unwrap();
    assert!(call(&wv, "vault_read", serde_json::json!({ "path": "invalid-utf8.md" })).is_err());
    assert_eq!(std::fs::read(d.path().join("invalid-utf8.md")).unwrap(), before);
}
