//! Plan 03-16: the filled `sync_*`/`auth_*` command bodies, exercised through the managed
//! `SyncManager`/`AuthManager` against in-process servers.
//!
//! What these assert (D-03/D-05/D-06/D-13):
//!   - `sync_now` runs the full sync-core orchestration through the manager and the progress events
//!     carry NO secret (no note bytes, no key) — only counts and a display path;
//!   - with E2E on, the server store holds ONLY ciphertext (no plaintext path/body canary, D-06);
//!   - a built-in account login stores its token keychain-only and flips status to signed-in, and
//!     no auth return value serializes a token (D-13);
//!   - the OAuth presets are editable + secret-free (D-10) and a custom issuer round-trips;
//!   - `auth_oauth_begin` emits `auth:phase` events carrying only {provider_id, phase} and stores
//!     no token on a failed discovery (single-flight wiring, events-up).

use std::sync::{Arc, Mutex};

use auth::{AuthKind, IssuerConfig};
use lattice_lib::auth_state::AuthManager;
use lattice_lib::kv::KvStore;
use lattice_lib::state::SecretsState;
use lattice_lib::sync_state::{SyncEventSink, SyncManager};
use secrets::{MemoryStore, SecretString};
use sync_core::{SyncEvent, SyncProviderConfig, SyncProviderKind, TokenProvider};
use vault_fs::VaultRoot;

// ---- shared fixtures -------------------------------------------------------------------------

/// The seeded plaintext canaries — none may appear in a secret-free event or the E2E server store.
const CANARY_PATH: &str = "Secret/Diary.md";
const CANARY_BODY: &[u8] = b"# Secret Note\n\nlattice-plaintext-canary PLAINTEXT-CANARY body\n";
const CANARIES: &[&[u8]] = &[b"Secret/Diary.md", b"# Secret Note", b"lattice-plaintext-canary", b"PLAINTEXT-CANARY"];

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

fn memory_secrets() -> SecretsState {
    SecretsState::new(Arc::new(MemoryStore::new()), redact::Registry::new())
}

fn fixed_token() -> TokenProvider {
    Arc::new(|| "test-token".to_string())
}

/// Records the secret-free `SyncEvent` stream the command would send to the webview.
#[derive(Default)]
struct RecSink(Mutex<Vec<SyncEvent>>);

impl SyncEventSink for RecSink {
    fn emit(&self, event: SyncEvent) {
        self.0.lock().unwrap().push(event);
    }
}

// ---- a minimal in-process custom sync backend (the 03-09 wire contract) ----------------------

#[derive(Clone)]
struct StoredBlob {
    file_id: String,
    meta_ct: Vec<u8>,
    blob_ct: Vec<u8>,
    vv_summary: Vec<u8>,
}

type ServerStore = Arc<Mutex<Vec<StoredBlob>>>;

#[derive(serde::Deserialize)]
struct Upload {
    meta_ct: Vec<u8>,
    blob_ct: Vec<u8>,
    vv_summary: Vec<u8>,
}

#[derive(serde::Serialize)]
struct BlobOut {
    meta_ct: Vec<u8>,
    blob_ct: Vec<u8>,
}

#[derive(serde::Serialize)]
struct ChangeOut {
    file_id: String,
    vv_summary: Vec<u8>,
    size: u64,
    deleted: bool,
}

/// Spin a tiny Bearer-guarded blob store that speaks exactly the `CustomBackendProvider` contract
/// (`GET /v1/changes`, `GET/PUT/DELETE /v1/blobs/{id}`), returning `(base_url, store)`.
async fn spawn_sync_server() -> (String, ServerStore) {
    use axum::extract::{Path, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::get;
    use axum::{Json, Router};

    let store: ServerStore = Arc::new(Mutex::new(Vec::new()));

    fn authed(headers: &HeaderMap) -> bool {
        headers.get("authorization").and_then(|v| v.to_str().ok()) == Some("Bearer test-token")
    }

    let app = Router::new()
        .route(
            "/v1/changes",
            get(|State(store): State<ServerStore>, headers: HeaderMap| async move {
                if !authed(&headers) {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                use axum::response::IntoResponse;
                let out: Vec<ChangeOut> = store
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|b| ChangeOut {
                        file_id: b.file_id.clone(),
                        vv_summary: b.vv_summary.clone(),
                        size: b.blob_ct.len() as u64,
                        deleted: false,
                    })
                    .collect();
                Json(out).into_response()
            }),
        )
        .route(
            "/v1/blobs/{id}",
            get(
                |State(store): State<ServerStore>, Path(id): Path<String>, headers: HeaderMap| async move {
                    use axum::response::IntoResponse;
                    if !authed(&headers) {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    match store.lock().unwrap().iter().find(|b| b.file_id == id) {
                        Some(b) => Json(BlobOut { meta_ct: b.meta_ct.clone(), blob_ct: b.blob_ct.clone() }).into_response(),
                        None => StatusCode::NOT_FOUND.into_response(),
                    }
                },
            )
            .put(
                |State(store): State<ServerStore>, Path(id): Path<String>, headers: HeaderMap, Json(up): Json<Upload>| async move {
                    use axum::response::IntoResponse;
                    if !authed(&headers) {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    let mut g = store.lock().unwrap();
                    let rec = StoredBlob { file_id: id.clone(), meta_ct: up.meta_ct, blob_ct: up.blob_ct, vv_summary: up.vv_summary };
                    match g.iter_mut().find(|b| b.file_id == id) {
                        Some(slot) => *slot = rec,
                        None => g.push(rec),
                    }
                    StatusCode::OK.into_response()
                },
            )
            .delete(
                |State(store): State<ServerStore>, Path(id): Path<String>, headers: HeaderMap| async move {
                    use axum::response::IntoResponse;
                    if !authed(&headers) {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    store.lock().unwrap().retain(|b| b.file_id != id);
                    StatusCode::OK.into_response()
                },
            ),
        )
        .with_state(store.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base, store)
}

/// A tiny built-in-account server: `POST /v1/sessions` returns a token for alice/correct-horse.
async fn spawn_account_server() -> String {
    use axum::response::IntoResponse;
    use axum::routing::post;
    use axum::{Json, Router};
    use serde_json::{json, Value};

    let app = Router::new()
        .route(
            "/v1/sessions",
            post(|Json(body): Json<Value>| async move {
                if body["username"] == "alice" && body["password"] == "correct horse" {
                    (axum::http::StatusCode::OK, Json(json!({ "token": "opaque-session-token-xyz" }))).into_response()
                } else {
                    axum::http::StatusCode::UNAUTHORIZED.into_response()
                }
            }),
        )
        .route(
            "/v1/accounts",
            post(|Json(_body): Json<Value>| async move {
                (axum::http::StatusCode::CREATED, Json(json!({ "account_id": "a1" }))).into_response()
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

fn custom_manager(base: &str) -> (tempfile::TempDir, KvStore, SyncManager) {
    let dir = tempfile::tempdir().unwrap();
    let kv = KvStore::open(dir.path()).unwrap();
    let mgr = SyncManager::load(&kv, dir.path());
    mgr.provider_set(
        &kv,
        SyncProviderConfig {
            id: None,
            name: "custom".into(),
            kind: SyncProviderKind::Custom,
            endpoint: Some(base.to_string()),
            make_default: true,
        },
    )
    .unwrap();
    (dir, kv, mgr)
}

fn vault_with(rel: &str, body: &[u8]) -> (tempfile::TempDir, VaultRoot) {
    let dir = tempfile::tempdir().unwrap();
    let root = VaultRoot::new(dir.path()).unwrap();
    let abs = dir.path().join(rel);
    if let Some(p) = abs.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(&abs, body).unwrap();
    (dir, root)
}

// ---- Task 1: sync_now + events ---------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn sync_now_through_manager_pushes_and_events_carry_no_secret() {
    let (base, store) = spawn_sync_server().await;
    let (_d, kv, mgr) = custom_manager(&base);
    let secrets = memory_secrets();
    let (_v, root) = vault_with("Note.md", b"# Note\n\nsecret-body-canary here\n");

    let sink = Arc::new(RecSink::default());
    let report = mgr
        .sync_now(&root, fixed_token(), None, &secrets, &kv, sink.clone())
        .await
        .expect("sync pass");

    assert_eq!(report.pushed, 1, "the one local note was pushed");
    assert_eq!(store.lock().unwrap().len(), 1, "server stored exactly one object");

    let events = sink.0.lock().unwrap().clone();
    assert!(events.iter().any(|e| matches!(e, SyncEvent::Start { .. })), "a Start event was emitted");
    assert!(events.iter().any(|e| matches!(e, SyncEvent::Done { .. })), "a Done event was emitted");
    // Events up: never a note byte, never a key — only counts + a display path.
    for e in &events {
        let json = serde_json::to_string(e).unwrap();
        assert!(!json.contains("secret-body-canary"), "a sync event leaked note content: {json}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sync_status_reflects_last_pass_and_active_provider() {
    let (base, _store) = spawn_sync_server().await;
    let (_d, kv, mgr) = custom_manager(&base);
    let secrets = memory_secrets();
    let (_v, root) = vault_with("A.md", b"# A\n");

    assert_eq!(mgr.status().provider_id.as_deref(), Some("p1"), "the configured provider is active");
    assert!(mgr.status().last_sync.is_none(), "no sync has run yet");

    mgr.sync_now(&root, fixed_token(), None, &secrets, &kv, Arc::new(RecSink::default())).await.unwrap();
    assert!(mgr.status().last_sync.is_some(), "status records the last sync time");
}

// ---- Task 1: E2E — server sees only ciphertext (D-06) ----------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn e2e_enable_then_sync_stores_only_ciphertext() {
    let (base, store) = spawn_sync_server().await;
    let (_d, kv, mgr) = custom_manager(&base);
    let secrets = memory_secrets();

    let kit = mgr.e2e_enable(&secrets, &kv).expect("enable e2e");
    // The show-once kit is ciphertext at rest (D-08): never a bare age identity.
    assert!(
        !kit.wrapped_identity.windows(14).any(|w| w == b"AGE-SECRET-KEY"),
        "the recovery kit must be age-scrypt ciphertext, not a bare key",
    );

    let (_v, root) = vault_with(CANARY_PATH, CANARY_BODY);
    let sink = Arc::new(RecSink::default());
    mgr.sync_now(&root, fixed_token(), None, &secrets, &kv, sink.clone()).await.expect("encrypted push");

    let blobs = store.lock().unwrap();
    assert_eq!(blobs.len(), 1, "exactly one encrypted object stored");
    let rec = &blobs[0];
    assert_ne!(rec.file_id, CANARY_PATH, "the server is keyed by an opaque file id, never the path");
    let mut raw = rec.meta_ct.clone();
    raw.extend_from_slice(&rec.blob_ct);
    for canary in CANARIES {
        assert!(!contains(&raw, canary), "plaintext canary {:?} leaked into the server store", String::from_utf8_lossy(canary));
    }
    // And no event leaked a canary either.
    for e in sink.0.lock().unwrap().iter() {
        let json = serde_json::to_string(e).unwrap();
        for canary in CANARIES {
            assert!(!json.contains(&String::from_utf8_lossy(canary).to_string()), "event leaked a canary: {json}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn e2e_status_tracks_enable_and_device_enrollment() {
    let (base, _store) = spawn_sync_server().await;
    let (_d, kv, mgr) = custom_manager(&base);
    let secrets = memory_secrets();

    let before = mgr.e2e_status(&secrets, &kv);
    assert!(!before.enabled && !before.device_enrolled, "fresh vault: no e2e, no device key");

    mgr.e2e_enable(&secrets, &kv).unwrap();
    let after = mgr.e2e_status(&secrets, &kv);
    assert!(after.enabled, "e2e is enabled");
    assert!(after.device_enrolled, "enabling enrolled this device's key");
    assert!(!after.locked, "an enrolled device is not locked (it holds the VDK)");
}

// ---- Task 2: built-in account (keychain-only token, D-13) ------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn account_login_stores_token_keychain_only_and_status_signed_in() {
    let base = spawn_account_server().await;
    let dir = tempfile::tempdir().unwrap();
    let kv = KvStore::open(dir.path()).unwrap();
    let auth = AuthManager::load(&kv, dir.path());
    let secrets = memory_secrets();

    let status = auth
        .account_login(&kv, &secrets, &base, "alice", SecretString::from("correct horse".to_string()))
        .await
        .expect("login succeeds");
    assert!(status.signed_in);
    assert_eq!(status.subject.as_deref(), Some("alice"));
    assert!(auth.status(&secrets).signed_in, "manager status reflects the signed-in account");

    // No auth return value serializes a token (D-13).
    let json = serde_json::to_string(&status).unwrap();
    assert!(!json.contains("opaque-session-token"), "auth status leaked the token: {json}");

    auth.logout(&kv, &secrets).unwrap();
    assert!(!auth.status(&secrets).signed_in, "logout cleared the keychain token");
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_password_does_not_sign_in() {
    let base = spawn_account_server().await;
    let dir = tempfile::tempdir().unwrap();
    let kv = KvStore::open(dir.path()).unwrap();
    let auth = AuthManager::load(&kv, dir.path());
    let secrets = memory_secrets();

    let err = auth
        .account_login(&kv, &secrets, &base, "alice", SecretString::from("nope".to_string()))
        .await
        .expect_err("bad password rejected");
    assert!(err.to_string().starts_with("[auth/invalid_credentials]"), "{err}");
    assert!(!auth.status(&secrets).signed_in);
}

// ---- Task 2: editable, secret-free presets + custom issuer (D-10) ----------------------------

#[test]
fn presets_are_editable_and_secret_free_and_custom_issuer_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let kv = KvStore::open(dir.path()).unwrap();
    let auth = AuthManager::load(&kv, dir.path());

    let presets = auth.preset_list();
    assert_eq!(presets.len(), 3, "Google/GitHub/Microsoft ship as editable presets");
    for p in &presets {
        assert!(p.client_id.is_empty(), "preset {} ships a blank client_id (BYO, D-10)", p.id);
        let json = serde_json::to_string(p).unwrap();
        assert!(!json.contains("secret"), "preset leaked a secret: {json}");
    }
    assert_eq!(presets.iter().find(|p| p.id == "github").map(|p| p.kind), Some(AuthKind::OAuth2), "github is OAuth2-only");

    let summary = auth
        .provider_set(&kv, IssuerConfig { issuer_url: "https://issuer.example.com".into(), client_id: "my-public-id".into(), scopes: vec!["openid".into()] })
        .expect("add a custom issuer");
    assert_eq!(summary.kind, AuthKind::Oidc);
    let json = serde_json::to_string(&summary).unwrap();
    assert!(!json.contains("secret"), "issuer summary leaked a secret: {json}");

    // Persisted + removable.
    let auth2 = AuthManager::load(&kv, dir.path());
    assert!(auth2.provider_remove(&kv, &summary.id).is_ok(), "the custom issuer persisted and removes");
}

// ---- Task 2: OAuth phase events carry only {provider_id, phase} ------------------------------

mod oauth_app {
    use super::*;
    use lattice_lib::commands::auth as ac;
    use serde_json::{json, Value};
    use tauri::ipc::{CallbackFn, InvokeBody};
    use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
    use tauri::webview::InvokeRequest;
    use tauri::{Listener, WebviewWindowBuilder};

    #[tokio::test(flavor = "multi_thread")]
    async fn oauth_begin_emits_phase_events_and_stores_no_token_on_failed_discovery() {
        let dir = tempfile::tempdir().unwrap();
        let kv = KvStore::open(dir.path()).unwrap();
        let auth = AuthManager::load(&kv, dir.path());
        // A custom issuer whose discovery endpoint refuses instantly (loopback, closed port).
        auth.provider_set(&kv, IssuerConfig { issuer_url: "http://127.0.0.1:1".into(), client_id: "cid".into(), scopes: vec!["openid".into()] }).unwrap();
        let provider_id = auth.preset_list(); // keep auth alive; id resolved below
        let _ = provider_id;

        let app = mock_builder()
            .manage(memory_secrets())
            .manage(auth)
            .manage(kv)
            .invoke_handler(tauri::generate_handler![ac::auth_oauth_begin, ac::auth_oauth_cancel, ac::auth_status])
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let wv = WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();

        let events: Arc<Mutex<Vec<Value>>> = Default::default();
        let sink = events.clone();
        wv.listen("auth:phase", move |e| {
            if let Ok(v) = serde_json::from_str::<Value>(e.payload()) {
                sink.lock().unwrap().push(v);
            }
        });

        // The custom issuer got id "issuer-1" (first custom issuer).
        let res = invoke(&wv, "auth_oauth_begin", json!({ "providerId": "issuer-1" }));
        assert!(res.is_err(), "discovery against a closed port must fail");

        let phases: Vec<String> = events.lock().unwrap().iter().filter_map(|e| e["phase"].as_str().map(str::to_string)).collect();
        assert_eq!(phases, ["started", "failed"], "a failed sign-in emits started then failed");
        // Each payload carries ONLY provider_id + phase (no URL, code, state or token).
        for p in events.lock().unwrap().iter() {
            let keys: Vec<String> = p.as_object().unwrap().keys().cloned().collect();
            assert_eq!(keys.len(), 2, "{p}");
            assert!(keys.contains(&"provider_id".to_string()) && keys.contains(&"phase".to_string()), "{p}");
        }

        // Not signed in, no token stored.
        let status = invoke(&wv, "auth_status", json!({})).expect("status");
        assert_eq!(status["signed_in"], Value::Bool(false));
    }

    fn invoke(wv: &tauri::WebviewWindow<tauri::test::MockRuntime>, cmd: &str, args: Value) -> Result<Value, String> {
        get_ipc_response(
            wv,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: InvokeBody::Json(args),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|b| b.deserialize::<Value>().unwrap())
        .map_err(|e| match e {
            Value::String(s) => s,
            other => other.to_string(),
        })
    }
}
