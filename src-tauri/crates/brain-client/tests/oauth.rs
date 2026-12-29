//! Plan 04-25: the OAuth 2.1 flow against a mock authorization server (BRAIN-02, D-11).
mod support;

use brain_client::auth::BrainAuth;
use brain_client::config::{AuthKind, BrainConfig, Transport};
use brain_client::oauth::{attach, KeychainCredentialStore, OAuthFlow, Opener};
use brain_client::session::BrainSession;
use brain_client::{BrainError, BrainId};
use secrets::{ExposeSecret, MemoryStore, SecretKey, SecretStore};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use support::recording_server::RecordingServer;

const FX: &str = "gbrain-capabilities";

fn cfg(id: &str, endpoint: &str) -> BrainConfig {
    BrainConfig {
        id: BrainId::parse(id).unwrap(),
        name: "t".into(),
        endpoint: endpoint.into(),
        transport: Transport::Http,
        auth: AuthKind::OAuth,
        scopes: vec![],
        oauth_scopes: vec![],
        enabled: true,
        preset_id: None,
        slot_overrides: BTreeMap::new(),
        lifecycle: None,
        allow_private_network: true,
        credential_origin: None,
        stdio: None,
    }
}

fn key(kind: &str, id: &str) -> SecretKey {
    SecretKey::new(kind, id).unwrap()
}

fn bundle(mem: &MemoryStore, id: &str) -> Option<String> {
    mem.get(&key("brain-oauth", id)).unwrap().map(|s| s.expose_secret().to_string())
}

/// Plays the browser: follows the authorization URL (302 to the loopback callback).
fn browser() -> Opener {
    support::install_ring();
    let client = reqwest::Client::new();
    Box::new(move |u| {
        let (c, u) = (client.clone(), u.to_string());
        tokio::spawn(async move {
            let _ = c.get(u).send().await;
        });
        Ok(())
    })
}

/// Opener that does nothing: the user never comes back.
fn absent() -> Opener {
    Box::new(|_| Ok(()))
}

/// Opener that sends the callback itself, with the given query instead of the real code.
fn forged(query: &'static str, body_out: Arc<std::sync::Mutex<Option<(String, String)>>>) -> Opener {
    support::install_ring();
    let client = support::no_redirect_client();
    Box::new(move |u| {
        let redirect = u.query_pairs().find(|(k, _)| k == "redirect_uri").unwrap().1.into_owned();
        let (c, url, out) = (client.clone(), format!("{redirect}?{query}"), body_out.clone());
        tokio::spawn(async move {
            if let Ok(r) = c.get(url).send().await {
                let headers = format!("{:?}", r.headers());
                let body = r.text().await.unwrap_or_default();
                *out.lock().unwrap() = Some((headers, body));
            }
        });
        Ok(())
    })
}

async fn refused(port: u16) -> bool {
    for _ in 0..50 {
        if tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

async fn sign_in(c: &BrainConfig, mem: &Arc<MemoryStore>, reg: &redact::Registry) {
    let store: Arc<dyn SecretStore> = mem.clone();
    let flow = OAuthFlow::begin(c, store, reg.clone(), browser()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), flow.wait()).await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn full_flow_stores_tokens_under_brain_oauth_key() {
    let s = RecordingServer::start(FX).await;
    s.enable_oauth(3600);
    let c = cfg("oa-full", &s.url);
    let mem = Arc::new(MemoryStore::new());
    sign_in(&c, &mem, &redact::Registry::new()).await;

    let b = bundle(&mem, "oa-full").expect("bundle under brain-oauth:<id>");
    let issued = s.issued_access_tokens();
    assert_eq!(issued.len(), 1);
    assert!(b.contains(&issued[0]), "bundle holds the issued access token");
    assert!(mem.get(&key("brain", "oa-full")).unwrap().is_none(), "nothing under brain:<id>");
    assert_eq!(s.oauth_registrations(), 1);
    assert_eq!(s.oauth_grants(), ["authorization_code"]);

    // The stored bundle drives a real session: every MCP request carries the issued token.
    s.clear_log();
    let store: Arc<dyn SecretStore> = mem.clone();
    let mgr = attach(&c, store, redact::Registry::new()).await.unwrap();
    let sess = BrainSession::connect(&c, BrainAuth::OAuth(Some(Box::new(mgr)))).await.unwrap();
    assert!(sess.tool_count().await.unwrap() > 0);
    // (rmcp's discovery also sends one body-less GET to the brain's own endpoint to read its
    // challenge; it carries no credential and goes to the same origin.)
    let mcp: Vec<_> = s.log().into_iter().filter(|r| r.path == "/mcp" && r.method == "POST").collect();
    assert!(mcp.len() >= 3, "{} rpc posts", mcp.len());
    for r in mcp {
        assert_eq!(r.authorization(), Some(format!("Bearer {}", issued[0]).as_str()), "{} {} {}", r.method, r.path, r.body);
    }
    sess.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_state_rejected() {
    let s = RecordingServer::start(FX).await;
    s.enable_oauth(3600);
    let mem = Arc::new(MemoryStore::new());
    let store: Arc<dyn SecretStore> = mem.clone();
    let out = Arc::new(std::sync::Mutex::new(None));
    let flow = OAuthFlow::begin(&cfg("oa-state", &s.url), store, redact::Registry::new(), forged("code=stolen&state=not-the-state", out))
        .await
        .unwrap();
    let port = flow.port();
    let r = tokio::time::timeout(Duration::from_secs(20), flow.wait()).await.unwrap();
    assert_eq!(r.unwrap_err(), BrainError::Invalid("state mismatch"));
    assert!(bundle(&mem, "oa-state").is_none(), "no tokens saved");
    assert!(s.oauth_grants().is_empty(), "no token exchange attempted");
    assert!(refused(port).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_releases_listener() {
    let s = RecordingServer::start(FX).await;
    s.enable_oauth(3600);
    let mem = Arc::new(MemoryStore::new());
    let store: Arc<dyn SecretStore> = mem.clone();
    let c = cfg("oa-cancel", &s.url);
    let flow = OAuthFlow::begin(&c, store.clone(), redact::Registry::new(), absent()).await.unwrap();
    let port = flow.port();
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok(), "listening while active");
    flow.cancel().await;
    assert!(refused(port).await, "listener closed after cancel");
    assert!(bundle(&mem, "oa-cancel").is_none());
    // The brain's flow slot is free again.
    let again = OAuthFlow::begin(&c, store, redact::Registry::new(), absent()).await.unwrap();
    again.cancel().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn timeout_leaves_no_listener_and_no_credentials() {
    let s = RecordingServer::start(FX).await;
    s.enable_oauth(3600);
    let mem = Arc::new(MemoryStore::new());
    let store: Arc<dyn SecretStore> = mem.clone();
    let flow = OAuthFlow::begin_with(&cfg("oa-timeout", &s.url), store, redact::Registry::new(), absent(), Duration::from_millis(300))
        .await
        .unwrap();
    let port = flow.port();
    let r = tokio::time::timeout(Duration::from_secs(20), flow.wait()).await.unwrap();
    assert_eq!(r.unwrap_err(), BrainError::Invalid("sign-in timed out"));
    assert!(refused(port).await);
    assert!(bundle(&mem, "oa-timeout").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn second_flow_refused() {
    let s = RecordingServer::start(FX).await;
    s.enable_oauth(3600);
    let mem = Arc::new(MemoryStore::new());
    let store: Arc<dyn SecretStore> = mem.clone();
    let c = cfg("oa-second", &s.url);
    let first = OAuthFlow::begin(&c, store.clone(), redact::Registry::new(), absent()).await.unwrap();
    let second = OAuthFlow::begin(&c, store, redact::Registry::new(), absent()).await;
    assert!(matches!(second, Err(BrainError::Invalid(_))));
    first.cancel().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn refresh_token_grant_used() {
    let s = RecordingServer::start(FX).await;
    s.enable_oauth(1); // expires at once: rmcp refreshes tokens with < 30 s left
    let c = cfg("oa-refresh", &s.url);
    let mem = Arc::new(MemoryStore::new());
    sign_in(&c, &mem, &redact::Registry::new()).await;
    let first = s.issued_access_tokens()[0].clone();

    let store: Arc<dyn SecretStore> = mem.clone();
    let mgr = attach(&c, store, redact::Registry::new()).await.unwrap();
    let fresh = mgr.get_access_token().await.unwrap();
    assert_ne!(fresh, first, "a new access token was minted");
    assert_eq!(s.oauth_grants(), ["authorization_code", "refresh_token"]);
    let b = bundle(&mem, "oa-refresh").unwrap();
    assert!(b.contains(&fresh) && !b.contains(&first), "refreshed bundle was saved");
}

#[tokio::test(flavor = "multi_thread")]
async fn callback_response_reflects_nothing() {
    let s = RecordingServer::start(FX).await;
    s.enable_oauth(3600);
    let mem = Arc::new(MemoryStore::new());
    let store: Arc<dyn SecretStore> = mem.clone();
    let out = Arc::new(std::sync::Mutex::new(None));
    let q = "code=REFLECT_CODE_CANARY&state=REFLECT_STATE_CANARY&error=REFLECT_ERR_CANARY&x=%3Cscript%3EREFLECT_X";
    let flow = OAuthFlow::begin(&cfg("oa-reflect", &s.url), store, redact::Registry::new(), forged(q, out.clone()))
        .await
        .unwrap();
    assert!(tokio::time::timeout(Duration::from_secs(20), flow.wait()).await.unwrap().is_err());
    let (headers, body) = loop {
        if let Some(v) = out.lock().unwrap().clone() {
            break v;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(!body.contains("REFLECT") && !headers.contains("REFLECT"), "{headers} {body}");
    assert!(body.contains("close this tab"));
}

#[tokio::test(flavor = "multi_thread")]
async fn load_registers_tokens_for_redaction() {
    let s = RecordingServer::start(FX).await;
    s.enable_oauth(3600);
    let c = cfg("oa-redact", &s.url);
    let mem = Arc::new(MemoryStore::new());
    sign_in(&c, &mem, &redact::Registry::new()).await;
    let access = s.issued_access_tokens()[0].clone();

    // A fresh process: empty registry. Loading the bundle must teach it the token.
    let reg = redact::Registry::new();
    let store: Arc<dyn SecretStore> = mem.clone();
    use rmcp::transport::auth::CredentialStore;
    let ks = KeychainCredentialStore::new(store, c.id.clone(), reg.clone()).unwrap();
    assert!(ks.load().await.unwrap().is_some());
    let line = redact::scrub(&format!("upstream echoed {access} here"), &reg);
    assert!(!line.contains(&access), "{line}");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_bundle_means_auth_required_without_network() {
    let s = RecordingServer::start(FX).await;
    s.enable_oauth(3600);
    let mem = Arc::new(MemoryStore::new());
    let store: Arc<dyn SecretStore> = mem.clone();
    let e = attach(&cfg("oa-none", &s.url), store, redact::Registry::new()).await.err();
    assert_eq!(e, Some(BrainError::AuthRequired));
    assert!(s.log().is_empty(), "nothing was sent");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_oauth_http_brains_can_begin() {
    let mem = Arc::new(MemoryStore::new());
    let store: Arc<dyn SecretStore> = mem.clone();
    let mut bearer = cfg("oa-kind", "http://127.0.0.1:9/mcp");
    bearer.auth = AuthKind::Bearer;
    let r = OAuthFlow::begin(&bearer, store, redact::Registry::new(), absent()).await;
    assert!(matches!(r, Err(BrainError::Invalid(_))));
}
