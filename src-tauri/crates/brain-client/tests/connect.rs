//! Plan 04-12: per-brain connect against the wire-recording mock (BRAIN-02, BRAIN-03, BRAIN-11).
mod support;

use brain_client::auth::BrainAuth;
use brain_client::config::{AuthKind, BrainConfig, Lifecycle, Transport};
use brain_client::session::BrainSession;
use brain_client::{BrainError, BrainId};
use secrets::SecretString;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use support::recording_server::{DiscoverMode, RecordingServer};

const FX: &str = "gbrain-capabilities";

fn cfg(endpoint: &str, allow_private: bool) -> BrainConfig {
    BrainConfig {
        id: BrainId::parse("t-conn").unwrap(),
        name: "t".into(),
        endpoint: endpoint.into(),
        transport: Transport::Http,
        auth: AuthKind::Bearer,
        scopes: vec![],
        oauth_scopes: vec![],
        enabled: true,
        preset_id: None,
        slot_overrides: BTreeMap::new(),
        lifecycle: None,
        allow_private_network: allow_private,
        credential_origin: None,
        stdio: None,
    }
}

fn bearer(t: &str) -> BrainAuth {
    BrainAuth::Bearer(SecretString::from(t.to_string()))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bearer_on_every_request() {
    let s = RecordingServer::start(FX).await;
    let sess = BrainSession::connect(&cfg(&s.url, true), bearer("tokCONN_a")).await.unwrap();
    assert!(sess.tools_cap);
    assert!(sess.tool_count().await.unwrap() > 0);
    let log = s.log();
    assert!(log.len() >= 3, "{} requests", log.len());
    for r in &log {
        assert_eq!(r.authorization(), Some("Bearer tokCONN_a"), "{} {}", r.method, r.path);
    }
    sess.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn b_none_auth_sends_no_authorization() {
    let s = RecordingServer::start(FX).await;
    let sess = BrainSession::connect(&cfg(&s.url, true), BrainAuth::None).await.unwrap();
    sess.tool_count().await.unwrap();
    assert!(!s.log().is_empty());
    assert!(s.log().iter().all(|r| r.authorization().is_none()));
}

#[tokio::test(flavor = "multi_thread")]
async fn c_wrong_or_missing_token_is_auth_required() {
    let s = RecordingServer::start(FX).await;
    s.require_bearer("right");
    assert_eq!(
        BrainSession::connect(&cfg(&s.url, true), bearer("wrongTOK")).await.err(),
        Some(BrainError::AuthRequired)
    );
    assert_eq!(
        BrainSession::connect(&cfg(&s.url, true), BrainAuth::None).await.err(),
        Some(BrainError::AuthRequired)
    );
    assert!(BrainSession::connect(&cfg(&s.url, true), bearer("right")).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn d_server_down_is_offline() {
    let s = RecordingServer::start(FX).await;
    s.set_down(true);
    assert_eq!(
        BrainSession::connect(&cfg(&s.url, true), bearer("tokCONN_d")).await.err(),
        Some(BrainError::Offline)
    );
    // refused connection
    let url = s.url.clone();
    drop(s);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        BrainSession::connect(&cfg(&url, true), bearer("tokCONN_d")).await.err(),
        Some(BrainError::Offline)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn e_redirect_is_never_followed() {
    let a = RecordingServer::start_named("A", FX).await;
    let b = RecordingServer::start_named("B", FX).await;
    a.respond_307_to(&b.url);
    let r = BrainSession::connect(&cfg(&a.url, true), bearer("tokCONN_e")).await;
    assert!(r.is_err());
    assert!(b.log().is_empty(), "redirect target was contacted: {:?}", b.log());
}

#[tokio::test(flavor = "multi_thread")]
async fn f_blocked_endpoints_make_no_request() {
    let s = RecordingServer::start(FX).await;
    // loopback without the opt-in
    assert!(matches!(
        BrainSession::connect(&cfg(&s.url, false), bearer("tokCONN_f")).await.err(),
        Some(BrainError::EndpointBlocked(_))
    ));
    for ep in ["http://169.254.169.254/mcp", "https://10.0.0.5/mcp", "https://169.254.169.254/mcp"] {
        for allow in [false, true] {
            let e = BrainSession::connect(&cfg(ep, allow), bearer("tokCONN_f")).await.err();
            if allow && ep.contains("10.0.0.5") {
                continue; // permitted by opt-in; would try the network
            }
            assert!(matches!(e, Some(BrainError::EndpointBlocked(_))), "{ep} allow={allow}: {e:?}");
        }
    }
    assert!(s.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn g_loopback_needs_allow_private() {
    let s = RecordingServer::start(FX).await;
    assert!(BrainSession::connect(&cfg(&s.url, false), BrainAuth::None).await.is_err());
    assert!(s.log().is_empty());
    assert!(BrainSession::connect(&cfg(&s.url, true), BrainAuth::None).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn h_hanging_discover_is_bounded_by_connect_timeout() {
    let s = RecordingServer::start(FX).await;
    s.set_discover(DiscoverMode::Hang);
    let t0 = Instant::now();
    let r = BrainSession::connect_with(&cfg(&s.url, true), bearer("tokCONN_h"), None, Duration::from_millis(800)).await;
    assert_eq!(r.err(), Some(BrainError::Offline));
    assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());

    // Pinning lifecycle=initialize skips discover entirely.
    let mut c = cfg(&s.url, true);
    c.lifecycle = Some(Lifecycle::Initialize);
    let t1 = Instant::now();
    assert!(BrainSession::connect(&c, bearer("tokCONN_h")).await.is_ok());
    assert!(t1.elapsed() < Duration::from_secs(5));
}

#[tokio::test(flavor = "multi_thread")]
async fn i_call_tool_roundtrip() {
    let s = RecordingServer::start(FX).await;
    let sess = BrainSession::connect(&cfg(&s.url, true), bearer("tokCONN_i")).await.unwrap();
    let args = serde_json::json!({"marker": "m1"}).as_object().cloned();
    let r = sess.call_tool("search", args).await.unwrap();
    assert!(!r.content.is_empty());
    assert_eq!(s.calls().len(), 1);
}
