//! Command-level brain config tests (plan 04-10): add/list/preset_list over mock IPC, and the
//! reserved `_brains` key is unreachable from the webview. Plan 04-13 adds capability discovery
//! and slot-mapping tests (slot_set, persistence, credential-change rediscovery) over mock IPC.
#[path = "../crates/brain-client/tests/support/recording_server.rs"]
#[allow(dead_code)]
mod recording_server;

use lattice_lib::brain_state::{AutoConfirmer, BrainConfirmer, BrainManager};
use lattice_lib::commands::{self, brain};
use lattice_lib::kv::KvStore;
use lattice_lib::state::SecretsState;
use recording_server::RecordingServer;
use std::sync::{Arc, Mutex};
use tauri::Listener;
use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{ipc::CallbackFn, ipc::InvokeBody, WebviewWindowBuilder};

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

fn setup() -> (tempfile::TempDir, tauri::App<tauri::test::MockRuntime>, Wv) {
    let d = tempfile::tempdir().unwrap();
    let kv = KvStore::open(d.path()).unwrap();
    let mgr = BrainManager::load(&kv, d.path());
    let a = mock_builder()
        .manage(kv)
        .manage(mgr)
        .manage(SecretsState::new(Arc::new(secrets::MemoryStore::new()), redact::Registry::new()))
        .manage(BrainConfirmer(Arc::new(AutoConfirmer(false))))
        .invoke_handler(tauri::generate_handler![
            brain::brain_preset_list,
            brain::brain_list,
            brain::brain_add,
            commands::kv::app_state_get,
            commands::kv::app_state_set
        ])
        .build(mock_context(noop_assets()))
        .unwrap();
    let w = WebviewWindowBuilder::new(&a, "main", Default::default()).build().unwrap();
    (d, a, w)
}

fn gbrain_input() -> serde_json::Value {
    serde_json::json!({"input": {
        "name": "gbrain", "endpoint": "http://127.0.0.1:8080/mcp", "transport": "http",
        "auth": "bearer", "scopes": ["read", "write"], "oauthScopes": [], "presetId": "gbrain",
        "allowPrivateNetwork": true, "stdio": null
    }})
}

#[test]
fn add_preset_then_list_has_no_credential() {
    let (_d, _a, w) = setup();
    call(&w, "brain_add", gbrain_input()).unwrap();
    let l = call(&w, "brain_list", serde_json::json!({})).unwrap();
    let l = l.as_array().unwrap();
    assert_eq!(l.len(), 1);
    assert_eq!(l[0]["hasCredential"], false);
    assert_eq!(l[0]["endpoint"], "http://127.0.0.1:8080/mcp");
    assert_eq!(l[0]["presetId"], "gbrain");
}

#[test]
fn webview_cannot_read_or_write_brains_key() {
    let (_d, _a, w) = setup();
    call(&w, "brain_add", gbrain_input()).unwrap();
    assert!(call(&w, "app_state_get", serde_json::json!({"key": "_brains"})).is_err());
    assert!(call(&w, "app_state_set", serde_json::json!({"key": "_brains", "value": "{}"})).is_err());
    assert_eq!(call(&w, "brain_list", serde_json::json!({})).unwrap().as_array().unwrap().len(), 1);
}

#[test]
fn state_json_has_brains_but_no_credential() {
    let (d, _a, w) = setup();
    call(&w, "brain_add", gbrain_input()).unwrap();
    let raw = std::fs::read_to_string(d.path().join("state.json")).unwrap();
    assert!(raw.contains("_brains"));
    assert!(!raw.contains("Bearer"));
    assert!(!raw.to_lowercase().contains("password"));
}

#[test]
fn blocked_endpoint_refused_at_add() {
    let (_d, _a, w) = setup();
    let mut b = gbrain_input();
    b["input"]["endpoint"] = "http://169.254.169.254/mcp".into();
    b["input"]["presetId"] = serde_json::Value::Null;
    let e = call(&w, "brain_add", b).unwrap_err();
    assert!(e.as_str().unwrap().starts_with("[brain/endpoint_blocked]"), "{e}");
    assert!(call(&w, "brain_list", serde_json::json!({})).unwrap().as_array().unwrap().is_empty());
}

#[test]
fn preset_list_returns_gbrain_without_secret_fields() {
    let (_d, _a, w) = setup();
    let v = call(&w, "brain_preset_list", serde_json::json!({})).unwrap();
    let p = &v.as_array().unwrap()[0];
    assert_eq!(p["id"], "gbrain");
    assert_eq!(p["endpoint"], "http://127.0.0.1:8080/mcp");
    let mut keys: Vec<_> = p.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["auth", "endpoint", "id", "name", "scopes", "slotMap"]);
}

// ---- plan 04-13: capabilities and slot mapping ------------------------------------------------

struct CapEnv {
    dir: tempfile::TempDir,
    _app: tauri::App<tauri::test::MockRuntime>,
    wv: Wv,
    caps_events: Arc<Mutex<Vec<String>>>,
}

fn cap_env() -> CapEnv {
    let dir = tempfile::tempdir().unwrap();
    let kv = KvStore::open(dir.path()).unwrap();
    let mgr = BrainManager::load(&kv, dir.path());
    let app = mock_builder()
        .manage(kv)
        .manage(mgr)
        .manage(SecretsState::new(Arc::new(secrets::MemoryStore::new()), redact::Registry::new()))
        .manage(BrainConfirmer(Arc::new(AutoConfirmer(false))))
        .invoke_handler(tauri::generate_handler![
            brain::brain_add,
            brain::brain_update,
            brain::brain_connect,
            brain::brain_set_credential,
            brain::brain_capabilities,
            brain::brain_slot_set
        ])
        .build(mock_context(noop_assets()))
        .unwrap();
    let wv = WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
    let caps_events = Arc::new(Mutex::new(Vec::new()));
    let e2 = caps_events.clone();
    wv.listen("brain:capabilities-changed", move |e| e2.lock().unwrap().push(e.payload().to_string()));
    CapEnv { dir, _app: app, wv, caps_events }
}

impl CapEnv {
    fn add(&self, name: &str, url: &str, auth: &str) -> String {
        let v = call(
            &self.wv,
            "brain_add",
            serde_json::json!({"input": {
                "name": name, "endpoint": url, "transport": "http", "auth": auth,
                "scopes": ["read", "write"], "oauthScopes": [], "presetId": null,
                "allowPrivateNetwork": true, "stdio": null
            }}),
        )
        .unwrap();
        v["id"].as_str().unwrap().to_string()
    }

    fn connect(&self, id: &str) -> serde_json::Value {
        call(&self.wv, "brain_connect", serde_json::json!({"brainId": id})).unwrap()
    }

    fn caps(&self, id: &str) -> Result<serde_json::Value, serde_json::Value> {
        call(&self.wv, "brain_capabilities", serde_json::json!({"brainId": id}))
    }

    fn slot_set(&self, id: &str, slot: &str, tool: Option<&str>, confirmed: bool) -> Result<serde_json::Value, serde_json::Value> {
        call(&self.wv, "brain_slot_set", serde_json::json!({"brainId": id, "slot": slot, "tool": tool, "confirmed": confirmed}))
    }
}

fn slot_of<'a>(p: &'a serde_json::Value, slot: &str) -> &'a serde_json::Value {
    p["slots"].as_array().unwrap().iter().find(|s| s["slot"] == slot).unwrap()
}

fn tool_names(p: &serde_json::Value) -> Vec<String> {
    p["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn capabilities_follow_connection_state() {
    let s = RecordingServer::start("generic-capabilities").await;
    let e = cap_env();
    let id = e.add("g", &s.url, "none");
    // never connected, nothing cached
    assert!(e.caps(&id).unwrap_err().as_str().unwrap().starts_with("[brain/offline]"));
    assert_eq!(e.connect(&id)["state"], "connected");
    let p = e.caps(&id).unwrap();
    assert_eq!(tool_names(&p), ["find_notes", "save_note", "fetch_doc"]);
    assert_eq!(slot_of(&p, "search")["source"], "suggested");
    assert_eq!(slot_of(&p, "search")["confirmed"], false);
    assert_eq!(slot_of(&p, "remember")["source"], "none");
    // a bearer brain without a credential reports auth_required
    let b = e.add("needs-auth", &s.url, "bearer");
    assert_eq!(e.connect(&b)["state"], "authRequired");
    assert!(e.caps(&b).unwrap_err().as_str().unwrap().starts_with("[brain/auth_required]"));
}

#[tokio::test(flavor = "multi_thread")]
async fn slot_set_override_and_clear_restore() {
    let s = RecordingServer::start("generic-capabilities").await;
    let e = cap_env();
    let id = e.add("g", &s.url, "none");
    e.connect(&id);
    let p = e.slot_set(&id, "search", Some("fetch_doc"), false).unwrap();
    let r = slot_of(&p, "search");
    assert_eq!((r["tool"].as_str(), r["source"].as_str(), r["confirmed"].as_bool()), (Some("fetch_doc"), Some("override"), Some(true)));
    assert_eq!(e.caps(&id).unwrap(), p);
    let p = e.slot_set(&id, "search", None, false).unwrap();
    assert_eq!(slot_of(&p, "search")["tool"], "find_notes");
    assert_eq!(slot_of(&p, "search")["source"], "suggested");
}

#[tokio::test(flavor = "multi_thread")]
async fn slot_set_remember_requires_confirmed() {
    let s = RecordingServer::start("generic-capabilities").await;
    let e = cap_env();
    let id = e.add("g", &s.url, "none");
    e.connect(&id);
    let err = e.slot_set(&id, "remember", Some("save_note"), false).unwrap_err();
    assert!(err.as_str().unwrap().starts_with("[brain/invalid]"), "{err}");
    assert_eq!(slot_of(&e.caps(&id).unwrap(), "remember")["source"], "none", "refusal must not map");
    let p = e.slot_set(&id, "remember", Some("save_note"), true).unwrap();
    let r = slot_of(&p, "remember");
    assert_eq!((r["tool"].as_str(), r["source"].as_str()), (Some("save_note"), Some("override")));
    // clearing needs no confirmation
    let p = e.slot_set(&id, "remember", None, false).unwrap();
    assert_eq!(slot_of(&p, "remember")["source"], "none");
}

#[tokio::test(flavor = "multi_thread")]
async fn slot_set_unknown_tool_refused() {
    let a = RecordingServer::start("generic-capabilities").await;
    let b = RecordingServer::start("gbrain-capabilities").await;
    let e = cap_env();
    let ia = e.add("a", &a.url, "none");
    let ib = e.add("b", &b.url, "none");
    e.connect(&ia);
    e.connect(&ib);
    for (id, tool) in [(&ia, "nope"), (&ia, "recall" /* only brain b has it */), (&ib, "find_notes")] {
        for slot in ["search", "remember"] {
            let err = e.slot_set(id, slot, Some(tool), true).unwrap_err();
            assert!(err.as_str().unwrap().starts_with("[brain/invalid]"), "{tool}: {err}");
        }
    }
    assert_eq!(slot_of(&e.caps(&ia).unwrap(), "remember")["source"], "none");
}

#[tokio::test(flavor = "multi_thread")]
async fn slot_override_persists_across_reload() {
    let s = RecordingServer::start("generic-capabilities").await;
    let e = cap_env();
    let id = e.add("g", &s.url, "none");
    e.connect(&id);
    e.slot_set(&id, "remember", Some("save_note"), true).unwrap();
    e.slot_set(&id, "getPage", Some("find_notes"), false).unwrap();
    // a fresh manager over the same data dir: config AND the cached discovery come back
    let kv2 = KvStore::open(e.dir.path()).unwrap();
    let mgr2 = BrainManager::load(&kv2, e.dir.path());
    let bid = brain_client::BrainId::parse(&id).unwrap();
    assert_eq!(mgr2.get(&bid).unwrap().slot_overrides.len(), 2);
    let p = serde_json::to_value(mgr2.capabilities(&bid).unwrap()).unwrap();
    assert_eq!(slot_of(&p, "remember")["tool"], "save_note");
    assert_eq!(slot_of(&p, "remember")["source"], "override");
    assert_eq!(slot_of(&p, "getPage")["tool"], "find_notes");
}

#[tokio::test(flavor = "multi_thread")]
async fn brain_update_cannot_set_the_remember_slot() {
    let s = RecordingServer::start("generic-capabilities").await;
    let e = cap_env();
    let id = e.add("g", &s.url, "none");
    e.connect(&id);
    let err = call(&e.wv, "brain_update", serde_json::json!({"brainId": id, "patch": {"slotOverrides": {"remember": "save_note"}}}))
        .unwrap_err();
    assert!(err.as_str().unwrap().starts_with("[brain/invalid]"), "{err}");
    // other slots may be patched
    call(&e.wv, "brain_update", serde_json::json!({"brainId": id, "patch": {"slotOverrides": {"search": "find_notes"}}})).unwrap();
    assert_eq!(slot_of(&e.caps(&id).unwrap(), "remember")["source"], "none");
}

#[tokio::test(flavor = "multi_thread")]
async fn credential_change_rediscovers() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    s.require_bearer("tokA-capability-cred-1");
    let e = cap_env();
    let id = e.add("g", &s.url, "bearer");
    call(&e.wv, "brain_set_credential", serde_json::json!({"brainId": id, "value": "tokA-capability-cred-1"})).unwrap();
    assert_eq!(e.connect(&id)["state"], "connected");
    assert_eq!(tool_names(&e.caps(&id).unwrap()).len(), 10);
    assert!(e.caps_events.lock().unwrap().is_empty());

    // the server now authorizes a different tool set for the new credential
    s.swap_capabilities("generic-capabilities");
    s.require_bearer("tokB-capability-cred-2");
    call(&e.wv, "brain_set_credential", serde_json::json!({"brainId": id, "value": "tokB-capability-cred-2"})).unwrap();
    assert_eq!(tool_names(&e.caps(&id).unwrap()), ["find_notes", "save_note", "fetch_doc"]);
    let ev = e.caps_events.lock().unwrap().clone();
    assert_eq!(ev.len(), 1, "{ev:?}");
    let v: serde_json::Value = serde_json::from_str(&ev[0]).unwrap();
    assert_eq!(v, serde_json::json!({"brainId": id}));
}

// ---- plan 04-24: stdio add needs a native confirmation ----------------------------------------

mod stdio_add {
    use super::*;
    use lattice_lib::brain_state::Confirmer;

    struct Recording {
        answer: bool,
        seen: Mutex<Vec<(String, String)>>,
    }

    impl Confirmer for Recording {
        fn confirm(&self, title: &str, message: &str) -> bool {
            self.seen.lock().unwrap().push((title.to_string(), message.to_string()));
            self.answer
        }
    }

    fn env(answer: bool) -> (tempfile::TempDir, tauri::App<tauri::test::MockRuntime>, Wv, Arc<Recording>) {
        let dir = tempfile::tempdir().unwrap();
        let kv = KvStore::open(dir.path()).unwrap();
        let mgr = BrainManager::load(&kv, dir.path());
        let rec = Arc::new(Recording { answer, seen: Mutex::new(vec![]) });
        let mem = Arc::new(secrets::MemoryStore::new());
        let app = mock_builder()
            .manage(kv)
            .manage(mgr)
            .manage(SecretsState::new(mem, redact::Registry::new()))
            .manage(BrainConfirmer(rec.clone()))
            .invoke_handler(tauri::generate_handler![
                brain::brain_list,
                brain::brain_add,
                brain::brain_update,
                brain::brain_set_credential
            ])
            .build(mock_context(noop_assets()))
            .unwrap();
        let wv = WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
        (dir, app, wv, rec)
    }

    fn input() -> serde_json::Value {
        serde_json::json!({"input": {
            "name": "local", "endpoint": "", "transport": "stdio", "auth": "bearer",
            "scopes": ["read"], "oauthScopes": [], "presetId": null, "allowPrivateNetwork": true,
            "stdio": {"command": "/usr/local/bin/some-mcp", "args": ["--vault", "/Users/x/v"], "credentialEnv": "SOME_MCP_TOKEN"}
        }})
    }

    #[test]
    fn denied_confirmation_stores_nothing() {
        let (d, _a, w, rec) = env(false);
        let e = call(&w, "brain_add", input()).unwrap_err();
        assert!(e.as_str().unwrap().starts_with("[brain/invalid]"), "{e}");
        assert!(call(&w, "brain_list", serde_json::json!({})).unwrap().as_array().unwrap().is_empty());
        assert_eq!(rec.seen.lock().unwrap().len(), 1);
        let raw = std::fs::read_to_string(d.path().join("state.json")).unwrap_or_default();
        assert!(!raw.contains("some-mcp"), "denied command was persisted");
    }

    #[test]
    fn confirmed_add_lists_as_stdio_and_skips_ssrf_checks() {
        let (_d, _a, w, rec) = env(true);
        let v = call(&w, "brain_add", input()).unwrap();
        assert_eq!(v["transport"], "stdio");
        assert_eq!(v["endpoint"], "stdio:some-mcp");
        let l = call(&w, "brain_list", serde_json::json!({})).unwrap();
        assert_eq!(l[0]["transport"], "stdio");
        assert_eq!(l[0]["hasCredential"], false);
        assert_eq!(rec.seen.lock().unwrap()[0].0, "Run local program?");
    }

    #[test]
    fn confirmation_text_has_command_and_args_but_no_credential() {
        let (_d, _a, w, rec) = env(true);
        let v = call(&w, "brain_add", input()).unwrap();
        let id = v["id"].as_str().unwrap().to_string();
        call(&w, "brain_set_credential", serde_json::json!({"brainId": id, "value": "CANARY-stdio-secret"})).unwrap();
        let seen = rec.seen.lock().unwrap();
        let (_, msg) = &seen[0];
        for needle in ["/usr/local/bin/some-mcp", "--vault", "/Users/x/v", "SOME_MCP_TOKEN"] {
            assert!(msg.contains(needle), "{needle} missing from: {msg}");
        }
        // arguments one per line
        assert!(msg.lines().any(|l| l == "--vault") && msg.lines().any(|l| l == "/Users/x/v"));
        assert!(!msg.contains("CANARY"));
    }

    #[test]
    fn invalid_stdio_specs_refused_before_confirmation() {
        let (_d, _a, w, rec) = env(true);
        for (cmd, envn) in [("relative/prog", "OK_VAR"), ("/bin/x", "PATH"), ("/bin/x", "LD_PRELOAD"), ("/bin/x", "DYLD_FOO")] {
            let mut i = input();
            i["input"]["stdio"]["command"] = cmd.into();
            i["input"]["stdio"]["credentialEnv"] = envn.into();
            assert!(call(&w, "brain_add", i).is_err(), "{cmd} {envn}");
        }
        let mut oauth = input();
        oauth["input"]["auth"] = "oauth".into();
        assert!(call(&w, "brain_add", oauth).is_err());
        assert!(rec.seen.lock().unwrap().is_empty(), "invalid specs must not reach the dialog");
    }

    #[test]
    fn command_is_immutable_after_add() {
        let (_d, _a, w, _rec) = env(true);
        let id = call(&w, "brain_add", input()).unwrap()["id"].as_str().unwrap().to_string();
        for patch in [
            serde_json::json!({"stdio": {"command": "/bin/evil", "args": [], "credentialEnv": null}}),
            serde_json::json!({"transport": "http"}),
            serde_json::json!({"endpoint": "stdio:evil"}),
            serde_json::json!({"endpoint": "https://evil.example.com/mcp"}),
        ] {
            assert!(call(&w, "brain_update", serde_json::json!({"brainId": id, "patch": patch})).is_err(), "{patch}");
        }
        // harmless edits still work
        call(&w, "brain_update", serde_json::json!({"brainId": id, "patch": {"name": "renamed"}})).unwrap();
        let l = call(&w, "brain_list", serde_json::json!({})).unwrap();
        assert_eq!(l[0]["endpoint"], "stdio:some-mcp");
    }

    #[test]
    fn credential_can_be_set_for_a_stdio_bearer_brain() {
        let (_d, _a, w, _rec) = env(true);
        let id = call(&w, "brain_add", input()).unwrap()["id"].as_str().unwrap().to_string();
        call(&w, "brain_set_credential", serde_json::json!({"brainId": id, "value": "tok-123"})).unwrap();
        assert_eq!(call(&w, "brain_list", serde_json::json!({})).unwrap()[0]["hasCredential"], true);
    }
}
