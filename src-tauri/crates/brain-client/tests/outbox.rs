//! Plan 04-21: single-target remember outbox (BRAIN-07, D-06).
mod support;

use brain_client::auth::BrainAuth;
use brain_client::config::{AuthKind, BrainConfig, LocalScope, Transport};
use brain_client::error::BrainError;
use brain_client::outbox::*;
use brain_client::preset;
use brain_client::session::BrainSession;
use brain_client::store::BrainStore;
use brain_client::types::{CapabilityProfile, QueueState, Slot};
use brain_client::{BrainId, WriteTarget};
use std::collections::BTreeMap;
use support::recording_server::RecordingServer;

fn cfg(endpoint: &str, scopes: Vec<LocalScope>) -> BrainConfig {
    BrainConfig {
        id: BrainId::parse("t-out").unwrap(),
        name: "t".into(),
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

fn fp(url: &str) -> String {
    brain_client::netpolicy::endpoint_fingerprint(&url::Url::parse(url).unwrap())
}

struct Rig {
    server: RecordingServer,
    cfg: BrainConfig,
    session: BrainSession,
    profile: CapabilityProfile,
    store: BrainStore,
    _dir: tempfile::TempDir,
}

async fn rig(fixture: &str, scopes: Vec<LocalScope>, use_preset: bool, override_remember: Option<&str>) -> Rig {
    let server = RecordingServer::start(fixture).await;
    let mut c = cfg(&server.url, scopes);
    if let Some(t) = override_remember {
        c.slot_overrides.insert(Slot::Remember, t.to_string());
    }
    let session = BrainSession::connect(&c, BrainAuth::None).await.unwrap();
    let pr = use_preset.then(|| preset::find("gbrain").unwrap());
    let profile = session.discover(&c, pr.as_ref()).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = BrainStore::open(dir.path(), &c.id, &fp(&server.url)).unwrap();
    Rig { server, cfg: c, session, profile, store, _dir: dir }
}

fn target(r: &Rig) -> WriteTarget {
    WriteTarget::new(r.cfg.id.clone())
}

#[tokio::test(flavor = "multi_thread")]
async fn gbrain_preset_enqueues_with_declared_request_id() {
    let r = rig("gbrain-capabilities", vec![LocalScope::Write], true, None).await;
    let p = prepare_remember(&r.cfg, &target(&r), &r.profile, "hello", None).unwrap();
    assert_eq!(p.tool, "remember");
    assert!(p.idempotent);
    let id = enqueue(&r.store, &p, &fp(&r.server.url)).unwrap();
    let it = get(&r.store, id).unwrap().unwrap();
    assert_eq!(it.state, QueueState::Pending);
    assert_eq!(it.preview, "hello");
    assert_eq!(list(&r.store).unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn scope_without_write_refused() {
    let r = rig("gbrain-capabilities", vec![LocalScope::Read], true, None).await;
    let e = prepare_remember(&r.cfg, &target(&r), &r.profile, "x", None).unwrap_err();
    assert_eq!(e, BrainError::Scope);
    assert!(r.server.calls().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn suggested_remember_refused() {
    let r = rig("generic-capabilities", vec![LocalScope::Write], false, None).await;
    let e = prepare_remember(&r.cfg, &target(&r), &r.profile, "x", None).unwrap_err();
    assert!(matches!(e, BrainError::Invalid(_)));
}

#[tokio::test(flavor = "multi_thread")]
async fn override_remember_accepted_without_idempotency_key() {
    let r = rig("generic-capabilities", vec![LocalScope::Write], false, Some("save_note")).await;
    let p = prepare_remember(&r.cfg, &target(&r), &r.profile, "body text", Some("t")).unwrap();
    assert!(!p.idempotent);
    let args: serde_json::Value = serde_json::from_str(&p.args_json).unwrap();
    assert_eq!(args, serde_json::json!({"content": "body text"}));
}

#[tokio::test(flavor = "multi_thread")]
async fn idempotency_injected_only_when_declared() {
    let g = rig("gbrain-capabilities", vec![LocalScope::Write], true, None).await;
    let p = prepare_remember(&g.cfg, &target(&g), &g.profile, "a", None).unwrap();
    let args: serde_json::Value = serde_json::from_str(&p.args_json).unwrap();
    assert_eq!(args["request_id"], p.client_request_id.as_str());
    let n = rig("generic-capabilities", vec![LocalScope::Write], false, Some("save_note")).await;
    let p = prepare_remember(&n.cfg, &target(&n), &n.profile, "a", None).unwrap();
    assert!(!p.args_json.contains(&p.client_request_id));
}

#[tokio::test(flavor = "multi_thread")]
async fn id_mismatch_and_bad_text_refused() {
    let r = rig("gbrain-capabilities", vec![LocalScope::Write], true, None).await;
    let other = WriteTarget::new(BrainId::parse("other").unwrap());
    assert!(matches!(prepare_remember(&r.cfg, &other, &r.profile, "x", None), Err(BrainError::Invalid(_))));
    for bad in ["".to_string(), "a\0b".to_string(), "x".repeat(100_001)] {
        assert!(matches!(prepare_remember(&r.cfg, &target(&r), &r.profile, &bad, None), Err(BrainError::Invalid(_))));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn illegal_transition_rejected() {
    let r = rig("gbrain-capabilities", vec![LocalScope::Write], true, None).await;
    let p = prepare_remember(&r.cfg, &target(&r), &r.profile, "x", None).unwrap();
    let id = enqueue(&r.store, &p, "fp").unwrap();
    assert!(mark_sent(&r.store, id).is_err(), "pending -> sent");
    assert!(release_held(&r.store, id, "fp").is_err());
    mark_sending(&r.store, id).unwrap();
    assert!(mark_sending(&r.store, id).is_err());
    mark_sent(&r.store, id).unwrap();
    assert!(mark_failed(&r.store, id, "x").is_err(), "sent is terminal");
    assert!(mark_sent(&r.store, 9999).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn send_one_happy_path_marks_sent() {
    let r = rig("gbrain-capabilities", vec![LocalScope::Write], true, None).await;
    let p = prepare_remember(&r.cfg, &target(&r), &r.profile, "note", None).unwrap();
    let id = enqueue(&r.store, &p, &fp(&r.server.url)).unwrap();
    r.server.clear_log();
    let st = send_one(&r.store, &r.session, &r.cfg, id, &fp(&r.server.url)).await.unwrap();
    assert_eq!(st, QueueState::Sent);
    let calls = r.server.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "remember");
    assert_eq!(calls[0].1["request_id"], p.client_request_id.as_str());
    assert_eq!(get(&r.store, id).unwrap().unwrap().attempts, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn tool_error_marks_failed() {
    let r = rig("gbrain-capabilities", vec![LocalScope::Write], true, None).await;
    r.server.tool_error("remember");
    let p = prepare_remember(&r.cfg, &target(&r), &r.profile, "note", None).unwrap();
    let id = enqueue(&r.store, &p, &fp(&r.server.url)).unwrap();
    let st = send_one(&r.store, &r.session, &r.cfg, id, &fp(&r.server.url)).await.unwrap();
    assert_eq!(st, QueueState::Failed);
    assert_eq!(get(&r.store, id).unwrap().unwrap().last_error.as_deref(), Some("tool_error"));
}

#[tokio::test(flavor = "multi_thread")]
async fn endpoint_fp_mismatch_holds_without_network() {
    let r = rig("gbrain-capabilities", vec![LocalScope::Write], true, None).await;
    let p = prepare_remember(&r.cfg, &target(&r), &r.profile, "note", None).unwrap();
    let id = enqueue(&r.store, &p, "old-fp").unwrap();
    r.server.clear_log();
    let st = send_one(&r.store, &r.session, &r.cfg, id, &fp(&r.server.url)).await.unwrap();
    assert_eq!(st, QueueState::Held);
    assert!(r.server.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_outcome_without_key_is_uncertain_never_retried() {
    let r = rig("generic-capabilities", vec![LocalScope::Write], false, Some("save_note")).await;
    let p = prepare_remember(&r.cfg, &target(&r), &r.profile, "note", None).unwrap();
    let id = enqueue(&r.store, &p, &fp(&r.server.url)).unwrap();
    r.server.set_down(true);
    let st = send_one(&r.store, &r.session, &r.cfg, id, &fp(&r.server.url)).await.unwrap();
    assert_eq!(st, QueueState::Uncertain);
    // No automatic path leaves `uncertain`.
    assert!(mark_sending(&r.store, id).is_err());
    assert!(release_held(&r.store, id, "fp").is_err());
}
