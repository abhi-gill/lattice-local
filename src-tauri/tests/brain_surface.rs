//! Brain command surface checks (plan 04-08).
//! Later plans that implement a command DELETE its `not_implemented` assertion; 04-21 removed brain_remember's.
use lattice_lib::commands::brain;
use std::collections::BTreeSet;
use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{ipc::CallbackFn, ipc::InvokeBody, WebviewWindowBuilder};

const EXPECTED: [&str; 27] = [
    "brain_preset_list", "brain_list", "brain_add", "brain_update", "brain_remove", "brain_set_credential",
    "brain_clear_credential", "brain_connect", "brain_disconnect", "brain_test_connection", "brain_capabilities",
    "brain_slot_set", "brain_search", "brain_search_cancel", "brain_recall", "brain_pages_list", "brain_page_get",
    "brain_skills_list", "brain_skill_get", "brain_remember", "brain_queue_list", "brain_queue_retry",
    "brain_queue_discard", "brain_oauth_begin", "brain_oauth_cancel", "brain_read", "brain_public_info",
];

fn src() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/commands/brain.rs")).unwrap()
}

fn fns(s: &str) -> Vec<(String, String)> {
    s.split("pub async fn ")
        .skip(1)
        .map(|c| {
            // commands may be generic over the runtime (`name<R: Runtime>(...)`)
            let name = c.split(['(', '<']).next().unwrap().to_string();
            (name, c.split(" -> ").next().unwrap().to_string())
        })
        .collect()
}

#[test]
fn surface_is_exactly_the_27_names() {
    let s = src();
    let got: BTreeSet<String> = fns(&s).into_iter().map(|f| f.0).collect();
    assert_eq!(got, EXPECTED.iter().map(|x| x.to_string()).collect::<BTreeSet<_>>());
    assert_eq!(s.matches("#[tauri::command]").count(), 27);
}

#[test]
fn no_name_contains_secret_word() {
    let needle = ["to", "ken"].concat();
    assert!(!src().to_lowercase().contains(&needle));
    let list = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/commands.list")).unwrap();
    assert!(!list.to_lowercase().contains(&needle));
}

#[test]
fn remember_is_single_id_and_first_params_are_scoped() {
    for (name, sig) in fns(&src()) {
        if name == "brain_remember" {
            assert!(sig.contains("brain_id: String") && !sig.contains("Vec<String>"));
        }
        let first = sig.split('(').nth(1).unwrap().trim();
        let ok = first.is_empty()
            || ["_brain_id", "_brain_ids", "_input", "_search_id", "search_id", "input", "brain_id"].iter().any(|p| first.starts_with(p));
        assert!(ok || name == "brain_preset_list" || name == "brain_list", "{name}");
    }
}

type Wv = tauri::WebviewWindow<tauri::test::MockRuntime>;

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

fn wv() -> (tauri::App<tauri::test::MockRuntime>, Wv) {
    let a = mock_builder()
        .invoke_handler(tauri::generate_handler![brain::brain_remember])
        .build(mock_context(noop_assets()))
        .unwrap();
    let w = WebviewWindowBuilder::new(&a, "main", Default::default()).build().unwrap();
    (a, w)
}

#[test]
fn remember_rejects_array_brain_id() {
    let (_a, w) = wv();
    let e = call(&w, "brain_remember", serde_json::json!({"brainId": ["a", "b"], "text": "t"})).unwrap_err();
    assert!(!e.as_str().unwrap().starts_with("[brain/not_implemented]"), "{e}");
}

#[test]
fn unlisted_command_is_not_routed() {
    let (_a, w) = wv();
    let e = call(&w, "brain_search", serde_json::json!({})).unwrap_err();
    assert!(e.as_str().unwrap().contains("not found") || e.to_string().contains("not found"), "{e}");
}

/// 04-25 implemented the OAuth commands: no brain command is a stub any more.
#[test]
fn no_command_stubs_remain() {
    let s = src();
    assert_eq!(s.matches("NotImplemented(\"brain_").count(), 0);
}
