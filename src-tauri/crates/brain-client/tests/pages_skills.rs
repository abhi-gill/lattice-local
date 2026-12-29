//! Plan 04-18: pages (BRAIN-08) and read-only skills (BRAIN-09) over the wire, through a mapped
//! tool or through MCP resources / prompts.
mod support;

use brain_client::auth::BrainAuth;
use brain_client::config::{AuthKind, BrainConfig, LocalScope, Transport};
use brain_client::netpolicy::{endpoint_fingerprint, validate_endpoint};
use brain_client::preset;
use brain_client::reads::{get_page, get_skill, list_pages, list_skills};
use brain_client::session::BrainSession;
use brain_client::store::BrainStore;
use brain_client::types::{CapabilityProfile, Slot, SlotSource};
use brain_client::{BrainError, BrainId};
use serde_json::json;
use std::collections::BTreeMap;
use support::recording_server::RecordingServer;

fn cfg(endpoint: &str, scopes: Vec<LocalScope>, preset_id: Option<&str>) -> BrainConfig {
    BrainConfig {
        id: BrainId::parse("t-pages").unwrap(),
        name: "Pages".into(),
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

/// Forces getPage onto the resource fallback (the generic fixture also has a fetch tool).
fn page_via_resources(p: &mut CapabilityProfile) {
    for r in &mut p.slots {
        if r.slot == Slot::GetPage {
            r.tool = None;
            r.source = SlotSource::ResourceFallback;
        }
    }
}

/// A resources+prompts-only brain written to a temp file (absolute fixture path).
fn temp_fixture(dir: &std::path::Path, resources: serde_json::Value, prompts: serde_json::Value) -> String {
    let path = dir.join("custom-brain.json");
    let body = json!({"serverInfo": {"name": "custom", "version": "0"}, "tools": [], "resources": resources, "prompts": prompts});
    std::fs::write(&path, serde_json::to_vec(&body).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_via_resources_fallback() {
    let s = RecordingServer::start("generic-capabilities").await;
    let mut r = rig(&s, vec![LocalScope::Read], None).await;
    page_via_resources(&mut r.profile);
    let list = list_pages(&r.cfg, &r.profile, Some(&r.session), &r.store, None, 0).await.unwrap();
    assert!(!list.stale);
    let ids: Vec<&str> = list.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["doc://handbook", "doc://faq"]);
    assert_eq!(list.items[0].title, "Handbook");
    let page = get_page(&r.cfg, &r.profile, Some(&r.session), &r.store, "doc://handbook", 0).await.unwrap();
    assert_eq!(page.title, "Handbook");
    assert!(page.body.contains("Generic handbook body."));
    assert!(!page.truncated && !page.stale);
    assert!(s.methods().iter().any(|m| m == "resources/read"));
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_via_tool_getpage_and_no_list_slot() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], Some("gbrain")).await;
    s.clear_log();
    let e = list_pages(&r.cfg, &r.profile, Some(&r.session), &r.store, None, 0).await.unwrap_err();
    assert!(matches!(e, BrainError::Invalid(_)));
    assert!(s.log().is_empty(), "no request for an unmapped slot");
    let page = get_page(&r.cfg, &r.profile, Some(&r.session), &r.store, "people/ada", 0).await.unwrap();
    let calls = s.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "get_page");
    assert_eq!(calls[0].1["slug"], "people/ada");
    assert_eq!(page.id, "people/ada");
    assert!(!page.body.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn page_body_scrubbed_and_capped() {
    let dir = tempfile::tempdir().unwrap();
    let big = "x".repeat(300 * 1024);
    let fx = temp_fixture(
        dir.path(),
        json!([
            {"uri": "doc://bidi", "name": "Bidi", "mimeType": "text/plain", "text": "safe\u{202E}evil\u{0007}text"},
            {"uri": "doc://big", "name": "Big", "mimeType": "text/plain", "text": big},
        ]),
        json!([]),
    );
    let s = RecordingServer::start(&fx).await;
    let r = rig(&s, vec![LocalScope::Read], None).await;
    let p = get_page(&r.cfg, &r.profile, Some(&r.session), &r.store, "doc://bidi", 0).await.unwrap();
    assert_eq!(p.body, "safeeviltext");
    let p = get_page(&r.cfg, &r.profile, Some(&r.session), &r.store, "doc://big", 0).await.unwrap();
    assert!(p.truncated);
    assert_eq!(p.body.len(), 256 * 1024);
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_offline_stale() {
    let s = RecordingServer::start("generic-capabilities").await;
    let mut r = rig(&s, vec![LocalScope::Read], None).await;
    page_via_resources(&mut r.profile);
    list_pages(&r.cfg, &r.profile, Some(&r.session), &r.store, None, 100).await.unwrap();
    get_page(&r.cfg, &r.profile, Some(&r.session), &r.store, "doc://faq", 100).await.unwrap();
    s.set_down(true);
    let later = 100 + 10 * 86_400; // expired entries are still served
    let list = list_pages(&r.cfg, &r.profile, Some(&r.session), &r.store, None, later).await.unwrap();
    assert!(list.stale && list.items.len() == 2);
    let p = get_page(&r.cfg, &r.profile, Some(&r.session), &r.store, "doc://faq", later).await.unwrap();
    assert!(p.stale && p.body.contains("Generic faq body."));
    let e = get_page(&r.cfg, &r.profile, Some(&r.session), &r.store, "doc://handbook", later).await.unwrap_err();
    assert_eq!(e, BrainError::Offline);
    // no session at all behaves the same
    let p = get_page(&r.cfg, &r.profile, None, &r.store, "doc://faq", later).await.unwrap();
    assert!(p.stale);
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_need_read_scope() {
    let s = RecordingServer::start("generic-capabilities").await;
    let mut r = rig(&s, vec![LocalScope::Write], None).await;
    page_via_resources(&mut r.profile);
    s.clear_log();
    let e = list_pages(&r.cfg, &r.profile, Some(&r.session), &r.store, None, 0).await.unwrap_err();
    assert_eq!(e, BrainError::Scope);
    let e = get_page(&r.cfg, &r.profile, Some(&r.session), &r.store, "doc://faq", 0).await.unwrap_err();
    assert_eq!(e, BrainError::Scope);
    let e = list_skills(&r.cfg, &r.profile, Some(&r.session), &r.store, 0).await.unwrap_err();
    assert_eq!(e, BrainError::Scope);
    let e = get_skill(&r.cfg, &r.profile, Some(&r.session), &r.store, "summarize", 0).await.unwrap_err();
    assert_eq!(e, BrainError::Scope);
    assert!(s.log().is_empty(), "network traffic for a refused read");
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_invalid_ids_make_no_request() {
    let s = RecordingServer::start("generic-capabilities").await;
    let mut r = rig(&s, vec![LocalScope::Read], None).await;
    page_via_resources(&mut r.profile);
    s.clear_log();
    for id in ["", "a\u{0000}b", "a\nb", &"x".repeat(2049)] {
        let e = get_page(&r.cfg, &r.profile, Some(&r.session), &r.store, id, 0).await.unwrap_err();
        assert!(matches!(e, BrainError::Invalid(_)), "{id:?}");
        let e = get_skill(&r.cfg, &r.profile, Some(&r.session), &r.store, id, 0).await.unwrap_err();
        assert!(matches!(e, BrainError::Invalid(_)), "{id:?}");
    }
    let e = list_pages(&r.cfg, &r.profile, Some(&r.session), &r.store, Some("c\u{0001}"), 0).await.unwrap_err();
    assert!(matches!(e, BrainError::Invalid(_)));
    assert!(s.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_tool_degraded_and_error_not_cached() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], Some("gbrain")).await;
    s.degraded_notice(true);
    get_page(&r.cfg, &r.profile, Some(&r.session), &r.store, "p/degraded", 0).await.unwrap();
    s.degraded_notice(false);
    s.tool_error("get_page");
    let e = get_page(&r.cfg, &r.profile, Some(&r.session), &r.store, "p/error", 0).await.unwrap_err();
    assert_eq!(e, BrainError::Invalid("tool_error"));
    s.set_down(true);
    for id in ["p/degraded", "p/error"] {
        let e = get_page(&r.cfg, &r.profile, Some(&r.session), &r.store, id, 0).await.unwrap_err();
        assert_eq!(e, BrainError::Offline, "{id}");
    }
}

// ---- skills ---------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn skills_via_prompts_fallback() {
    let s = RecordingServer::start("generic-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], None).await;
    let list = list_skills(&r.cfg, &r.profile, Some(&r.session), &r.store, 0).await.unwrap();
    let ids: Vec<&str> = list.iter().map(|k| k.id.as_str()).collect();
    assert_eq!(ids, ["summarize", "triage"]);
    assert!(list.iter().all(|k| k.body.is_none() && !k.stale));
    assert_eq!(list[0].description.as_deref(), Some("Summarize the current note."));
    s.clear_log();
    let sk = get_skill(&r.cfg, &r.profile, Some(&r.session), &r.store, "summarize", 0).await.unwrap();
    assert_eq!(sk.body.as_deref(), Some("Summarize the following note in three bullets."));
    // display-only: exactly one prompts/get, never a tool call
    assert!(s.calls().is_empty());
    let gets: Vec<_> = s.log().into_iter().filter(|r| r.rpc_method().as_deref() == Some("prompts/get")).collect();
    assert_eq!(gets.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn skills_slot_none_is_invalid() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], Some("gbrain")).await;
    s.clear_log();
    let e = list_skills(&r.cfg, &r.profile, Some(&r.session), &r.store, 0).await.unwrap_err();
    assert!(matches!(e, BrainError::Invalid(_)));
    let e = get_skill(&r.cfg, &r.profile, Some(&r.session), &r.store, "x", 0).await.unwrap_err();
    assert!(matches!(e, BrainError::Invalid(_)));
    assert!(s.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn skills_offline_stale() {
    let s = RecordingServer::start("generic-capabilities").await;
    let r = rig(&s, vec![LocalScope::Read], None).await;
    list_skills(&r.cfg, &r.profile, Some(&r.session), &r.store, 5).await.unwrap();
    get_skill(&r.cfg, &r.profile, Some(&r.session), &r.store, "triage", 5).await.unwrap();
    s.set_down(true);
    let list = list_skills(&r.cfg, &r.profile, Some(&r.session), &r.store, 5 + 86_400).await.unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.iter().all(|k| k.stale));
    let sk = get_skill(&r.cfg, &r.profile, Some(&r.session), &r.store, "triage", 5 + 86_400).await.unwrap();
    assert!(sk.stale);
    assert_eq!(sk.body.as_deref(), Some("Decide whether this item needs action."));
    let e = get_skill(&r.cfg, &r.profile, Some(&r.session), &r.store, "summarize", 5).await.unwrap_err();
    assert_eq!(e, BrainError::Offline);
}

#[tokio::test(flavor = "multi_thread")]
async fn skill_body_capped_and_scrubbed() {
    let dir = tempfile::tempdir().unwrap();
    let big = "y".repeat(300 * 1024);
    let fx = temp_fixture(
        dir.path(),
        json!([]),
        json!([
            {"name": "<script>alert(1)</script>", "description": "d", "text": "do\u{202E}this\u{0007}now"},
            {"name": "big", "description": "d", "text": big},
        ]),
    );
    let s = RecordingServer::start(&fx).await;
    let r = rig(&s, vec![LocalScope::Read], None).await;
    let list = list_skills(&r.cfg, &r.profile, Some(&r.session), &r.store, 0).await.unwrap();
    assert_eq!(list[0].name, "<script>alert(1)</script>");
    let sk = get_skill(&r.cfg, &r.profile, Some(&r.session), &r.store, "<script>alert(1)</script>", 0).await.unwrap();
    assert_eq!(sk.body.as_deref(), Some("dothisnow"));
    assert_eq!(sk.name, "<script>alert(1)</script>");
    let sk = get_skill(&r.cfg, &r.profile, Some(&r.session), &r.store, "big", 0).await.unwrap();
    assert_eq!(sk.body.unwrap().len(), 256 * 1024);
}
