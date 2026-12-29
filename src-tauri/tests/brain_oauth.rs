//! Plan 04-25: OAuth 2.1 sign-in through the real command bodies, against the mock authorization
//! server (BRAIN-02, D-11). The system browser is replaced by a fake that follows the redirects.
mod support;

use serde_json::json;
use support::iso_app::IsoApp;
use support::recording_server::RecordingServer;

const FX: &str = "gbrain-capabilities";

async fn oauth_server(name: &str) -> RecordingServer {
    let s = RecordingServer::start_named(name, FX).await;
    s.enable_oauth(3600);
    s
}

#[tokio::test(flavor = "multi_thread")]
async fn begin_emits_phases_then_connects() {
    let s = oauth_server("OA1").await;
    let app = IsoApp::new(&[&s]).await;
    let id = app.add_oauth_brain("oa1", &s.url, true).await;

    app.oauth_sign_in(&id).await;
    assert_eq!(app.auth_phases(&id), ["started", "waiting", "success"]);
    assert_eq!(app.health_of(&id).await, "connected");
    // The event carries only a brain id and a phase word.
    for p in app.auth_payloads() {
        let keys: Vec<_> = p.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys.len(), 2, "{p}");
        assert!(keys.contains(&"brainId".to_string()) && keys.contains(&"phase".to_string()), "{p}");
    }

    // A read goes out with the issued access token on the wire.
    let issued = s.issued_access_tokens();
    assert!(!issued.is_empty());
    s.clear_log();
    let ev = app.search(&[&id], "oauth-q").await;
    assert!(ev.iter().any(|e| e["kind"] == "batch"), "no rows: {ev:?}");
    let posts: Vec<_> = s.log().into_iter().filter(|r| r.method == "POST" && r.path == "/mcp").collect();
    assert!(!posts.is_empty());
    for r in posts {
        let a = r.authorization().expect("authorization header").to_string();
        assert!(issued.iter().any(|t| a == format!("Bearer {t}")), "unexpected authorization on the wire");
    }
    assert!(app.keychain_exists("brain-oauth", &id));
    assert!(!app.keychain_exists("brain", &id));
}

#[tokio::test(flavor = "multi_thread")]
async fn sign_out_sets_auth_required() {
    let s = oauth_server("OA2").await;
    let app = IsoApp::new(&[&s]).await;
    let id = app.add_oauth_brain("oa2", &s.url, true).await;
    app.oauth_sign_in(&id).await;
    assert_eq!(app.health_of(&id).await, "connected");

    app.oauth_sign_out(&id).await.unwrap();
    assert_eq!(app.health_of(&id).await, "authRequired");
    assert!(!app.keychain_exists("brain-oauth", &id), "bundle removed");
    // Signed out: the next connect is refused locally and sends nothing.
    s.clear_log();
    let h = app.connect(&id).await.unwrap();
    assert_eq!(h["state"], "authRequired");
    assert!(s.log().is_empty(), "sign-out left a brain that still talks to the server");
}

#[tokio::test(flavor = "multi_thread")]
async fn connect_without_sign_in_is_auth_required_and_silent() {
    let s = oauth_server("OA3").await;
    let app = IsoApp::new(&[&s]).await;
    let id = app.add_oauth_brain("oa3", &s.url, true).await;
    let h = app.connect(&id).await.unwrap();
    assert_eq!(h["state"], "authRequired");
    assert!(s.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn oauth_brain_refuses_static_credential() {
    let s = oauth_server("OA4").await;
    let app = IsoApp::new(&[&s]).await;
    let id = app.add_oauth_brain("oa4", &s.url, true).await;
    let e = app.invoke_raw("brain_set_credential", json!({"brainId": id, "value": "static-secret-value"})).await.unwrap_err();
    assert!(e.starts_with("[brain/invalid]"), "{e}");
    assert!(!e.contains("static-secret-value"));
    assert!(!app.keychain_exists("brain", &id));
}

#[tokio::test(flavor = "multi_thread")]
async fn begin_on_bearer_brain_refused() {
    let s = oauth_server("OA5").await;
    let app = IsoApp::new(&[&s]).await;
    let id = app.add_brain("bearer", &s.url, &["read"], true).await;
    let e = app.oauth_begin(&id).await.unwrap_err();
    assert!(e.starts_with("[brain/invalid]"), "{e}");
    assert!(app.auth_phases(&id).is_empty(), "a refused begin emits nothing");
    assert!(s.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_without_flow_is_ok() {
    let s = oauth_server("OA6").await;
    let app = IsoApp::new(&[&s]).await;
    let id = app.add_oauth_brain("oa6", &s.url, true).await;
    app.oauth_cancel(&id).await.unwrap();
    assert!(app.auth_phases(&id).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn endpoint_origin_edit_purges_oauth_credential() {
    let a = oauth_server("OA7a").await;
    let b = oauth_server("OA7b").await;
    let app = IsoApp::new(&[&a, &b]).await;
    let id = app.add_oauth_brain("oa7", &a.url, true).await;
    app.seed_secret("brain", &id, "seeded-bearer-value");
    app.seed_secret("brain-oauth", &id, "{\"client_id\":\"x\"}");
    assert!(app.keychain_exists("brain", &id) && app.keychain_exists("brain-oauth", &id));

    app.update_endpoint(&id, &b.url).await;
    assert!(!app.keychain_exists("brain", &id), "bearer entry must be purged");
    assert!(!app.keychain_exists("brain-oauth", &id), "oauth bundle must be purged");
}
