//! Plan 04-12: BrainManager connect / disconnect / test_connection, health events, generation
//! invalidation and log hygiene, against the wire-recording mock.
#[path = "../crates/brain-client/tests/support/recording_server.rs"]
#[allow(dead_code)]
mod recording_server;

use brain_client::config::{AuthKind, BrainPatch, LocalScope, NewBrain, Transport};
use brain_client::types::Health;
use brain_client::{BrainError, BrainId};
use lattice_lib::brain_state::BrainManager;
use lattice_lib::kv::KvStore;
use lattice_lib::state::SecretsState;
use recording_server::RecordingServer;
use secrets::MemoryStore;
use std::sync::{Arc, Mutex};
use tauri::test::{mock_builder, mock_context, noop_assets};
use tauri::{Listener, WebviewWindowBuilder};

const FX: &str = "gbrain-capabilities";
const TOK: &str = "tokCONNECT_CANARY_1234";

struct Env {
    _dir: tempfile::TempDir,
    app: tauri::App<tauri::test::MockRuntime>,
    kv: KvStore,
    mgr: BrainManager,
    secrets: SecretsState,
    events: Arc<Mutex<Vec<String>>>,
    caps_events: Arc<Mutex<Vec<String>>>,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let kv = KvStore::open(dir.path()).unwrap();
    let mgr = BrainManager::load(&kv, dir.path());
    let app = mock_builder().build(mock_context(noop_assets())).unwrap();
    let wv = WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let e2 = events.clone();
    wv.listen("brain:health", move |e| e2.lock().unwrap().push(e.payload().to_string()));
    let caps_events = Arc::new(Mutex::new(Vec::new()));
    let e3 = caps_events.clone();
    wv.listen("brain:capabilities-changed", move |e| e3.lock().unwrap().push(e.payload().to_string()));
    let secrets = SecretsState::new(Arc::new(MemoryStore::new()), redact::Registry::new());
    Env { _dir: dir, app, kv, mgr, secrets, events, caps_events }
}

impl Env {
    fn add(&self, name: &str, url: &str) -> BrainId {
        let s = self
            .mgr
            .add(
                &self.kv,
                self.secrets.store.as_ref(),
                NewBrain {
                    name: name.into(),
                    endpoint: url.into(),
                    transport: Transport::Http,
                    auth: AuthKind::Bearer,
                    scopes: vec![LocalScope::Read],
                    oauth_scopes: vec![],
                    preset_id: None,
                    allow_private_network: true,
                    stdio: None,
                },
            )
            .unwrap();
        s.id
    }

    fn cred(&self, id: &BrainId, v: &str) {
        self.mgr.set_credential(&self.kv, &self.secrets, id, v).unwrap();
    }

    async fn connect(&self, id: &BrainId) -> Result<brain_client::types::BrainHealth, BrainError> {
        self.mgr.connect(self.app.handle(), &self.secrets, id).await
    }

    fn health_events(&self) -> Vec<serde_json::Value> {
        // Listener callbacks are delivered synchronously for Rust-side emit_to in the mock runtime.
        self.events.lock().unwrap().iter().map(|p| serde_json::from_str(p).unwrap()).collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn connect_with_credential_is_connected_and_emits_one_event() {
    let s = RecordingServer::start(FX).await;
    let e = env();
    let id = e.add("a", &s.url);
    e.cred(&id, TOK);
    let h = e.connect(&id).await.unwrap();
    assert_eq!(h.state, Health::Connected);
    assert!(h.protocol.is_some());
    assert!(s.log().iter().all(|r| r.authorization() == Some(&format!("Bearer {TOK}"))));
    let ev = e.health_events();
    assert_eq!(ev.len(), 1, "{ev:?}");
    let mut keys: Vec<_> = ev[0].as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert!(keys == ["brainId", "state"] || keys == ["brainId", "detail", "state"], "{keys:?}");
    assert_eq!(ev[0]["brainId"], id.as_str());
    assert_eq!(ev[0]["state"], "connected");
    assert!(!ev[0].to_string().contains(TOK));
    assert_eq!(e.mgr.health(&id), Health::Connected);
    assert_eq!(e.mgr.list(e.secrets.store.as_ref())[0].health, Health::Connected);
}

#[tokio::test(flavor = "multi_thread")]
async fn connect_without_credential_is_auth_required_not_error() {
    let s = RecordingServer::start(FX).await;
    let e = env();
    let id = e.add("a", &s.url);
    let h = e.connect(&id).await.unwrap();
    assert_eq!(h.state, Health::AuthRequired);
    assert!(s.log().is_empty(), "no request without a credential");
    assert_eq!(e.health_events()[0]["state"], "authRequired");
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_credential_is_auth_required_and_down_is_offline() {
    let s = RecordingServer::start(FX).await;
    s.require_bearer("someone-else");
    let e = env();
    let id = e.add("a", &s.url);
    e.cred(&id, TOK);
    assert_eq!(e.connect(&id).await.unwrap().state, Health::AuthRequired);
    s.require_bearer(TOK);
    assert_eq!(e.connect(&id).await.unwrap().state, Health::Connected);
    s.set_down(true);
    let h = e.connect(&id).await.unwrap();
    assert_eq!(h.state, Health::Offline);
    assert_eq!(e.mgr.health(&id), Health::Offline);
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_and_disabled_are_errors() {
    let s = RecordingServer::start(FX).await;
    let e = env();
    assert_eq!(e.connect(&BrainId::parse("nope").unwrap()).await.unwrap_err(), BrainError::UnknownBrain);
    let id = e.add("a", &s.url);
    e.mgr
        .update(&e.kv, &e.secrets, &id, BrainPatch { enabled: Some(false), ..Default::default() })
        .unwrap();
    assert!(matches!(e.connect(&id).await, Err(BrainError::Invalid(_))));
    assert!(s.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn origin_change_invalidates_runtime_and_next_connect_is_fresh() {
    let a = RecordingServer::start_named("A", FX).await;
    let c = RecordingServer::start_named("C", FX).await;
    let e = env();
    let id = e.add("a", &a.url);
    e.cred(&id, TOK);
    assert_eq!(e.connect(&id).await.unwrap().state, Health::Connected);
    let gen0 = e.mgr.generation(&id);

    e.mgr
        .update(&e.kv, &e.secrets, &id, BrainPatch { endpoint: Some(c.url.clone()), ..Default::default() })
        .unwrap();
    assert!(e.mgr.generation(&id) > gen0);
    assert_eq!(e.mgr.health(&id), Health::Disconnected, "old runtime must be gone");
    a.clear_log();

    // credential was purged on the origin change: connect sends nothing to C
    assert_eq!(e.connect(&id).await.unwrap().state, Health::AuthRequired);
    assert!(c.log().is_empty());

    e.cred(&id, "tokNEW_ORIGIN_CRED_9");
    assert_eq!(e.connect(&id).await.unwrap().state, Health::Connected);
    assert!(a.log().is_empty(), "old origin contacted after the edit");
    assert!(c.log().iter().all(|r| r.authorization() == Some("Bearer tokNEW_ORIGIN_CRED_9")));
}

#[tokio::test(flavor = "multi_thread")]
async fn disconnect_and_remove_drop_the_runtime() {
    let s = RecordingServer::start(FX).await;
    let e = env();
    let id = e.add("a", &s.url);
    e.cred(&id, TOK);
    e.connect(&id).await.unwrap();
    e.mgr.disconnect(e.app.handle(), &id).await.unwrap();
    assert_eq!(e.mgr.health(&id), Health::Disconnected);
    e.connect(&id).await.unwrap();
    e.mgr
        .remove(&e.kv, &e.secrets, &lattice_lib::brain_state::AutoConfirmer(true), &id, false)
        .unwrap();
    assert_eq!(e.mgr.health(&id), Health::Disconnected);
    assert_eq!(e.connect(&id).await.unwrap_err(), BrainError::UnknownBrain);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_connection_uses_throwaway_session() {
    let s = RecordingServer::start(FX).await;
    let e = env();
    let id = e.add("a", &s.url);
    e.cred(&id, TOK);
    let h = e.mgr.test_connection(&e.secrets, &id).await.unwrap();
    assert_eq!(h.state, Health::Connected);
    assert_eq!(e.mgr.health(&id), Health::Disconnected, "live runtime must not be created or replaced");
    assert!(e.health_events().is_empty(), "test_connection must not emit live health");
    s.set_down(true);
    assert_eq!(e.mgr.test_connection(&e.secrets, &id).await.unwrap().state, Health::Offline);
}

#[tokio::test(flavor = "multi_thread")]
async fn connect_reregisters_credential_in_a_fresh_registry() {
    let s = RecordingServer::start(FX).await;
    let e = env();
    let id = e.add("a", &s.url);
    let probe = "plain-opaque-secret-value-xyz";
    e.cred(&id, probe);
    let fresh = SecretsState::new(e.secrets.store.clone(), redact::Registry::new());
    assert_eq!(redact::scrub(probe, &fresh.registry), probe, "precondition: fresh registry knows nothing");
    e.mgr.connect(e.app.handle(), &fresh, &id).await.unwrap();
    assert_eq!(redact::scrub(probe, &fresh.registry), redact::REDACTED, "connect must re-register");
}

#[tokio::test(flavor = "multi_thread")]
async fn list_changed_rediscovers_and_emits_one_capabilities_event() {
    let s = RecordingServer::start(FX).await;
    s.enable_sse();
    let e = env();
    let id = e.add("a", &s.url);
    e.cred(&id, TOK);
    assert_eq!(e.connect(&id).await.unwrap().state, Health::Connected);
    assert_eq!(e.mgr.capabilities(&id).unwrap().tools.len(), 10);
    assert!(e.caps_events.lock().unwrap().is_empty(), "connect itself announces nothing");

    // wait until the live SSE stream is open on the server, then change the tools and announce it
    let t0 = std::time::Instant::now();
    while !s.log().iter().any(|r| r.method == "GET") && t0.elapsed() < std::time::Duration::from_secs(5) {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    s.swap_capabilities("generic-capabilities");
    s.notify_list_changed();

    let t0 = std::time::Instant::now();
    while e.caps_events.lock().unwrap().is_empty() && t0.elapsed() < std::time::Duration::from_secs(8) {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(800)).await; // settle: still exactly one
    let ev = e.caps_events.lock().unwrap().clone();
    assert_eq!(ev.len(), 1, "{ev:?}");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&ev[0]).unwrap(), serde_json::json!({"brainId": id.as_str()}));
    let names: Vec<_> = e.mgr.capabilities(&id).unwrap().tools.into_iter().map(|t| t.name).collect();
    assert_eq!(names, ["find_notes", "save_note", "fetch_doc"]);
}
