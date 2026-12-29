//! brain_read engine (`reads::read_tool`) and brain_public_info probes over the wire.
mod support;

use brain_client::auth::BrainAuth;
use brain_client::config::{AuthKind, BrainConfig, LocalScope, Transport};
use brain_client::public_info::public_info;
use brain_client::reads::read_tool;
use brain_client::session::BrainSession;
use brain_client::types::CapabilityProfile;
use brain_client::{BrainError, BrainId};
use serde_json::json;
use std::collections::BTreeMap;
use support::recording_server::RecordingServer;

const FX: &str = "readtools-capabilities";

fn cfg(endpoint: &str, scopes: Vec<LocalScope>) -> BrainConfig {
    BrainConfig {
        id: BrainId::parse("t-read-tool").unwrap(),
        name: "ReadTool".into(),
        endpoint: endpoint.into(),
        transport: Transport::Http,
        auth: AuthKind::None,
        scopes,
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

async fn rig(s: &RecordingServer) -> (BrainConfig, CapabilityProfile, BrainSession) {
    let c = cfg(&s.url, vec![LocalScope::Read]);
    let session = BrainSession::connect(&c, BrainAuth::None).await.unwrap();
    let profile = session.discover(&c, None).await.unwrap();
    (c, profile, session)
}

fn tools_called(s: &RecordingServer) -> Vec<String> {
    s.calls().into_iter().map(|(t, _)| t).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn allowlisted_offered_tool_is_called_once_with_its_args() {
    let s = RecordingServer::start_named("A", FX).await;
    let (c, p, sess) = rig(&s).await;
    s.clear_log();
    let r = read_tool(&c, &p, Some(&sess), "schema_stats", &json!({"type": "person"})).await.unwrap();
    assert_eq!(r.tool, "schema_stats");
    assert_eq!(r.text, "A: person");
    assert!(!r.is_error && !r.truncated && !r.stale);
    assert_eq!(s.calls(), vec![("schema_stats".to_string(), json!({"type": "person"}))]);

    // null args become an empty object
    let r = read_tool(&c, &p, Some(&sess), "whoami", &serde_json::Value::Null).await.unwrap();
    assert_eq!(r.text, "A: ");
}

#[tokio::test(flavor = "multi_thread")]
async fn tool_error_is_reported_not_raised() {
    let s = RecordingServer::start_named("A", FX).await;
    let (c, p, sess) = rig(&s).await;
    s.tool_error("whoami");
    let r = read_tool(&c, &p, Some(&sess), "whoami", &json!({})).await.unwrap();
    assert!(r.is_error);
}

#[tokio::test(flavor = "multi_thread")]
async fn refusals_never_reach_the_wire() {
    let s = RecordingServer::start_named("A", FX).await;
    let (c, p, sess) = rig(&s).await;
    s.clear_log();
    // allowlisted but not offered by this brain
    assert_eq!(
        read_tool(&c, &p, Some(&sess), "get_tags", &json!({})).await,
        Err(BrainError::Invalid("tool not offered by this brain"))
    );
    // offered by the brain but not allowlisted (and write-shaped)
    assert_eq!(read_tool(&c, &p, Some(&sess), "put_page", &json!({})).await, Err(BrainError::Invalid("tool not allowed")));
    assert_eq!(read_tool(&c, &p, Some(&sess), "search", &json!({"query": "q"})).await, Err(BrainError::Invalid("tool not allowed")));
    // bad arguments
    let deep = json!({"a": {"b": {"c": {"d": {}}}}});
    assert!(read_tool(&c, &p, Some(&sess), "whoami", &deep).await.is_err());
    let big = json!({"k": "x".repeat(5000)});
    assert!(read_tool(&c, &p, Some(&sess), "whoami", &big).await.is_err());
    assert!(read_tool(&c, &p, Some(&sess), "whoami", &json!([1])).await.is_err());
    // no Read scope
    let mut ro = c.clone();
    ro.scopes = vec![LocalScope::Write];
    assert_eq!(read_tool(&ro, &p, Some(&sess), "whoami", &json!({})).await, Err(BrainError::Scope));
    // no session: offline, nothing sent
    assert_eq!(read_tool(&c, &p, None, "whoami", &json!({})).await, Err(BrainError::Offline));
    assert!(tools_called(&s).is_empty(), "refused reads reached the server: {:?}", s.calls());
    assert!(s.log().is_empty(), "refused reads produced traffic");
}

#[tokio::test(flavor = "multi_thread")]
async fn public_info_reads_health_and_metadata_without_credentials() {
    let s = RecordingServer::start_named("A", FX).await;
    s.enable_oauth(3600);
    let info = public_info(&cfg(&s.url, vec![LocalScope::Read])).await.unwrap();
    assert_eq!(info.endpoint, s.url);
    let h = info.health.expect("health");
    assert_eq!((h.status.as_str(), h.version.as_deref(), h.engine.as_deref()), ("ok", Some("0.0.0-test"), Some("A")));
    assert_eq!(info.auth_servers.len(), 1);
    assert!(info.error.is_none(), "{:?}", info.error);
    let log = s.log();
    let mut paths: Vec<String> = log.iter().map(|r| r.path.clone()).collect();
    paths.sort();
    assert_eq!(paths, ["/.well-known/oauth-protected-resource", "/health"]);
    for r in &log {
        assert_eq!(r.method, "GET");
        assert!(r.authorization().is_none(), "public probe carried an Authorization header");
        assert!(r.header("cookie").is_none());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn public_info_failures_fill_error() {
    let s = RecordingServer::start_named("A", FX).await;
    // no OAuth: the metadata 405s (GET is not a resource here), health answers
    let info = public_info(&cfg(&s.url, vec![])).await.unwrap();
    assert!(info.health.is_some());
    assert_eq!(info.error.as_deref(), Some("resource metadata: HTTP 405"));

    s.set_down(true);
    let info = public_info(&cfg(&s.url, vec![])).await.unwrap();
    assert!(info.health.is_none());
    assert!(info.error.as_deref().unwrap().contains("health: HTTP 503"), "{:?}", info.error);

    // redirects are never followed
    let c = RecordingServer::start_named("C", FX).await;
    s.set_down(false);
    s.respond_307_to(&c.url);
    let info = public_info(&cfg(&s.url, vec![])).await.unwrap();
    assert!(info.error.as_deref().unwrap().contains("health: HTTP 307"), "{:?}", info.error);
    assert!(c.log().is_empty(), "307 was followed");
}

#[tokio::test(flavor = "multi_thread")]
async fn public_info_refuses_blocked_endpoints_and_stdio_without_traffic() {
    let s = RecordingServer::start_named("A", FX).await;
    let mut c = cfg(&s.url, vec![]);
    c.allow_private_network = false;
    let info = public_info(&c).await.unwrap();
    assert!(info.health.is_none());
    assert!(info.error.as_deref().unwrap().starts_with("[brain/endpoint_blocked]"), "{:?}", info.error);
    assert!(s.log().is_empty());

    let mut st = cfg("stdio:x", vec![]);
    st.transport = Transport::Stdio;
    assert_eq!(public_info(&st).await, Err(BrainError::Invalid("not an http brain")));
}

#[tokio::test(flavor = "multi_thread")]
async fn public_info_caps_large_bodies() {
    use axum::{routing::get, Router};
    let app = Router::new()
        .route("/health", get(|| async { "x".repeat(32 * 1024) }))
        .route("/.well-known/oauth-protected-resource", get(|| async { (axum::http::StatusCode::NOT_FOUND, "") }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let info = public_info(&cfg(&format!("http://{addr}/mcp"), vec![])).await.unwrap();
    task.abort();
    assert!(info.health.is_none());
    // a missing metadata document is not an error
    assert_eq!(info.error.as_deref(), Some("health: response too large"));
    assert!(info.auth_servers.is_empty() && info.scopes_supported.is_empty());
}
