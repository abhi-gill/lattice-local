//! Plan 04-16: single-brain search / recall over the wire (BRAIN-05, BRAIN-06, BRAIN-10).
mod support;

use brain_client::auth::BrainAuth;
use brain_client::config::{AuthKind, BrainConfig, LocalScope, Transport};
use brain_client::netpolicy::{endpoint_fingerprint, validate_endpoint};
use brain_client::preset;
use brain_client::reads::read_one;
use brain_client::session::BrainSession;
use brain_client::store::BrainStore;
use brain_client::types::{CapabilityProfile, ItemKind, Slot};
use brain_client::{BrainError, BrainId};
use std::collections::BTreeMap;
use support::recording_server::RecordingServer;

fn cfg(endpoint: &str, scopes: Vec<LocalScope>, preset_id: Option<&str>) -> BrainConfig {
    BrainConfig {
        id: BrainId::parse("t-reads").unwrap(),
        name: "Reads".into(),
        endpoint: endpoint.into(),
        transport: Transport::Http,
        auth: AuthKind::None,
        scopes,
        oauth_scopes: vec![],
        enabled: true,
        preset_id: preset_id.map(str::to_string),
        slot_overrides: BTreeMap::new(),
        lifecycle: None,
        allow_private_network: true,
        credential_origin: None,
        stdio: None,
    }
}

struct Rig {
    cfg: BrainConfig,
    profile: CapabilityProfile,
    session: BrainSession,
    store: BrainStore,
    _dir: tempfile::TempDir,
}

async fn rig(s: &RecordingServer, scopes: Vec<LocalScope>, preset_id: Option<&str>) -> Rig {
    let cfg = cfg(&s.url, scopes, preset_id);
    let session = BrainSession::connect(&cfg, BrainAuth::None).await.unwrap();
    let pr = preset_id.and_then(preset::find);
    let profile = session.discover(&cfg, pr.as_ref()).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let fp = endpoint_fingerprint(&validate_endpoint(&cfg.endpoint, true).unwrap());
    let store = BrainStore::open(dir.path(), &cfg.id, &fp).unwrap();
    Rig { cfg, profile, session, store, _dir: dir }
}

fn tools_called(s: &RecordingServer) -> Vec<String> {
    s.calls().into_iter().map(|(t, _)| t).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn search_attributes_and_ranks_rows() {
    let s = RecordingServer::start_named("A", "gbrain-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], Some("gbrain")).await;
    let out = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "needle", 10, 0).await.unwrap();
    assert!(!out.stale && !out.degraded);
    assert_eq!(out.items.len(), 2);
    for (i, it) in out.items.iter().enumerate() {
        assert_eq!(it.brain_id, r.cfg.id);
        assert_eq!(it.brain_name, "Reads");
        assert_eq!(it.rank, i as u32 + 1);
        assert_eq!(it.kind, ItemKind::Search);
        assert!(!it.stale);
    }
    assert_eq!(out.items[0].snippet, "needle");
}

#[tokio::test(flavor = "multi_thread")]
async fn recall_uses_distinct_tool() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], Some("gbrain")).await;
    s.clear_log();
    let a = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "q1", 5, 0).await.unwrap();
    let b = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Recall, "q1", 5, 0).await.unwrap();
    assert_eq!(tools_called(&s), ["search", "recall"]);
    assert_eq!(a.items[0].kind, ItemKind::Search);
    assert_eq!(b.items[0].kind, ItemKind::Fact);
}

#[tokio::test(flavor = "multi_thread")]
async fn generic_brain_adapter_maps_q_and_max() {
    let s = RecordingServer::start("generic-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], None).await;
    s.clear_log();
    let out = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "hello", 7, 0).await;
    let calls = s.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "find_notes");
    assert_eq!(calls[0].1["q"], "hello");
    assert_eq!(calls[0].1["max"], 7);
    assert!(calls[0].1.get("query").is_none() && calls[0].1.get("limit").is_none());
    // The generic mock answers with a plain text block: one row, not an error.
    assert!(out.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn limit_is_clamped() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], Some("gbrain")).await;
    s.clear_log();
    read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "q", 9999, 0).await.unwrap();
    read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "q2", 0, 0).await.unwrap();
    let calls = s.calls();
    assert_eq!(calls[0].1["limit"], 50);
    assert_eq!(calls[1].1["limit"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn read_scope_required_zero_network() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let r = rig(&s, vec![LocalScope::Write], Some("gbrain")).await;
    s.clear_log();
    let e = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "q", 5, 0).await.unwrap_err();
    assert_eq!(e, BrainError::Scope);
    assert!(s.log().is_empty(), "network traffic for a refused read");
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_query_and_slot_make_no_request() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], Some("gbrain")).await;
    s.clear_log();
    for q in ["", "a\u{0000}b", &"x".repeat(2001)] {
        let e = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, q, 5, 0).await.unwrap_err();
        assert!(matches!(e, BrainError::Invalid(_)));
    }
    let e = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Remember, "q", 5, 0).await.unwrap_err();
    assert!(matches!(e, BrainError::Invalid(_)));
    assert!(s.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn unmapped_slot_is_invalid() {
    // generic fixture has no recall-like tool
    let s = RecordingServer::start("generic-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], None).await;
    s.clear_log();
    let e = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Recall, "q", 5, 0).await.unwrap_err();
    assert!(matches!(e, BrainError::Invalid(_)));
    assert!(s.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn offline_serves_stale_cache() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], Some("gbrain")).await;
    let fresh = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "cached-q", 5, 100).await.unwrap();
    assert!(!fresh.stale);
    s.set_down(true);
    // far past the 24 h TTL: expired entries are still served, flagged stale
    let stale = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "cached-q", 5, 100 + 10 * 86_400)
        .await
        .unwrap();
    assert!(stale.stale);
    assert_eq!(stale.items.len(), fresh.items.len());
    assert!(stale.items.iter().all(|i| i.stale && i.brain_id == r.cfg.id));
    // a query never seen before has nothing to fall back on
    let e = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "new-q", 5, 100).await.unwrap_err();
    assert_eq!(e, BrainError::Offline);
    // recall has its own cache namespace
    let e = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Recall, "cached-q", 5, 100).await.unwrap_err();
    assert_eq!(e, BrainError::Offline);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_session_serves_cache_or_offline() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], Some("gbrain")).await;
    read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "k", 5, 0).await.unwrap();
    let hit = read_one(&r.cfg, &r.profile, None, &r.store, Slot::Search, "k", 5, 0).await.unwrap();
    assert!(hit.stale);
    let miss = read_one(&r.cfg, &r.profile, None, &r.store, Slot::Search, "other", 5, 0).await.unwrap_err();
    assert_eq!(miss, BrainError::Offline);
}

#[tokio::test(flavor = "multi_thread")]
async fn degraded_not_cached() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], Some("gbrain")).await;
    s.degraded_notice(true);
    let out = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "thin", 5, 0).await.unwrap();
    assert!(out.degraded && !out.stale);
    assert!(out.items.iter().all(|i| i.degraded));
    s.set_down(true);
    let e = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "thin", 5, 0).await.unwrap_err();
    assert_eq!(e, BrainError::Offline, "a degraded result must not be served from cache");
}

#[tokio::test(flavor = "multi_thread")]
async fn tool_error_is_error_and_not_cached() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], Some("gbrain")).await;
    s.tool_error("search");
    let e = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "bad", 5, 0).await.unwrap_err();
    assert_eq!(e, BrainError::Invalid("tool_error"));
    s.set_down(true);
    let e = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "bad", 5, 0).await.unwrap_err();
    assert_eq!(e, BrainError::Offline);
}

#[tokio::test(flavor = "multi_thread")]
async fn auth_required_is_not_masked_by_cache() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], Some("gbrain")).await;
    read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "authq", 5, 0).await.unwrap();
    s.require_bearer("secret-that-the-session-lacks");
    let e = read_one(&r.cfg, &r.profile, Some(&r.session), &r.store, Slot::Search, "authq", 5, 0).await.unwrap_err();
    assert_eq!(e, BrainError::AuthRequired);
}
