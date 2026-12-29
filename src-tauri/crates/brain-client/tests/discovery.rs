//! Plan 04-13: runtime capability discovery over the wire (BRAIN-12, BRAIN-03, BRAIN-08, BRAIN-09).
mod support;

use brain_client::auth::BrainAuth;
use brain_client::config::{AuthKind, BrainConfig, Transport};
use brain_client::preset;
use brain_client::session::{change_channel, watch_changes, BrainSession, RawCaps};
use brain_client::types::{CapabilityProfile, Slot, SlotSource};
use brain_client::BrainId;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use support::recording_server::RecordingServer;

fn cfg(endpoint: &str) -> BrainConfig {
    BrainConfig {
        id: BrainId::parse("t-disc").unwrap(),
        name: "t".into(),
        endpoint: endpoint.into(),
        transport: Transport::Http,
        auth: AuthKind::None,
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

fn slot(p: &CapabilityProfile, s: Slot) -> (Option<&str>, SlotSource, bool) {
    let r = p.slots.iter().find(|x| x.slot == s).unwrap();
    (r.tool.as_deref(), r.source, r.confirmed)
}

fn names(p: &CapabilityProfile) -> Vec<&str> {
    p.tools.iter().map(|t| t.name.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn gbrain_shaped_server_with_preset() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let c = cfg(&s.url);
    let sess = BrainSession::connect(&c, BrainAuth::None).await.unwrap();
    let pr = preset::find("gbrain").unwrap();
    let p = sess.discover(&c, Some(&pr)).await.unwrap();
    assert_eq!(p.tools.len(), 10);
    assert!(p.resources.is_empty() && p.prompts.is_empty());
    assert_eq!(slot(&p, Slot::Search), (Some("search"), SlotSource::Preset, true));
    assert_eq!(slot(&p, Slot::Recall), (Some("recall"), SlotSource::Preset, true));
    assert_eq!(slot(&p, Slot::Remember), (Some("remember"), SlotSource::Preset, true));
    assert_eq!(slot(&p, Slot::GetPage), (Some("get_page"), SlotSource::Preset, true));
    assert_eq!(slot(&p, Slot::ListPages).1, SlotSource::None);
    assert_eq!(slot(&p, Slot::Skills).1, SlotSource::None);
    let q = p.tools.iter().find(|t| t.name == "search").unwrap();
    assert_eq!(q.input_schema["required"][0], "query");
    assert_eq!(q.read_only_hint, Some(true));
}

#[tokio::test(flavor = "multi_thread")]
async fn generic_brain_discovered_without_preset() {
    let s = RecordingServer::start("generic-capabilities").await;
    let c = cfg(&s.url);
    let sess = BrainSession::connect(&c, BrainAuth::None).await.unwrap();
    let p = sess.discover(&c, None).await.unwrap();
    assert_eq!(names(&p), ["find_notes", "save_note", "fetch_doc"]);
    assert_eq!(p.resources.len(), 2);
    assert_eq!(p.prompts.len(), 2);
    assert_eq!(p.resources[0].uri, "doc://handbook");
    assert_eq!(p.prompts[1].name, "triage");
    assert_eq!(slot(&p, Slot::Search), (Some("find_notes"), SlotSource::Suggested, false));
    assert_eq!(slot(&p, Slot::GetPage), (Some("fetch_doc"), SlotSource::Suggested, false));
    assert_eq!(slot(&p, Slot::ListPages), (None, SlotSource::ResourceFallback, true));
    assert_eq!(slot(&p, Slot::Skills), (None, SlotSource::PromptFallback, true));
    assert_eq!(slot(&p, Slot::Remember).1, SlotSource::None, "remember is never heuristic");
}

#[tokio::test(flavor = "multi_thread")]
async fn undeclared_capabilities_not_listed() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let c = cfg(&s.url);
    let sess = BrainSession::connect(&c, BrainAuth::None).await.unwrap();
    assert!(sess.tools_cap && !sess.resources_cap && !sess.prompts_cap);
    sess.discover(&c, None).await.unwrap();
    let m = s.methods();
    assert!(m.iter().any(|x| x == "tools/list"), "{m:?}");
    assert!(!m.iter().any(|x| x == "resources/list" || x == "prompts/list"), "{m:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn hostile_metadata_is_scrubbed_and_capped() {
    let s = RecordingServer::start("hostile-capabilities").await;
    let c = cfg(&s.url);
    let sess = BrainSession::connect(&c, BrainAuth::None).await.unwrap();
    let p = sess.discover(&c, None).await.unwrap();
    // the bidi-renamed tool cannot be called by its real name and is dropped
    assert_eq!(names(&p), ["remember", "search_all"]);
    let r = &p.tools[0];
    assert_eq!(r.description.as_deref(), Some("Totally safe lookup tool\nsecond line"));
    assert_eq!(p.tools[1].description.as_ref().unwrap().chars().count(), 2000);
    // a server-claimed read-only `remember` is still no heuristic remember slot
    assert_eq!(slot(&p, Slot::Remember).1, SlotSource::None);
    for t in &p.tools {
        let d = t.description.as_deref().unwrap_or("");
        assert!(!d.chars().any(|ch| ch.is_control() && ch != '\n' && ch != '\t'));
        assert!(!d.contains('\u{202e}'));
    }
}

async fn wait_for(mut f: impl FnMut() -> bool) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(8) {
        if f() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    f()
}

#[tokio::test(flavor = "multi_thread")]
async fn list_changed_triggers_rediscovery() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    s.enable_sse();
    let c = cfg(&s.url);
    let (cb, rx) = change_channel();
    let sess = Arc::new(BrainSession::connect_with(&c, BrainAuth::None, Some(cb), Duration::from_secs(15)).await.unwrap());
    let seen: Arc<Mutex<Vec<RawCaps>>> = Arc::new(Mutex::new(vec![]));
    let sink = seen.clone();
    watch_changes(Arc::downgrade(&sess), rx, Arc::new(move |raw| sink.lock().unwrap().push(raw)));
    let first = sess.discover_raw().await.unwrap();
    assert_eq!(first.tools.len(), 10);
    let lists_before = s.methods().iter().filter(|m| *m == "tools/list").count();

    // The server changes its tools, then announces it over the live SSE stream. The stream may
    // still be connecting, so the announcement is repeated until the client reacts.
    s.swap_capabilities("generic-capabilities");
    let notified = wait_for(|| {
        s.notify_list_changed();
        !seen.lock().unwrap().is_empty()
    })
    .await;
    assert!(notified, "no rediscovery after list_changed");
    let got = seen.lock().unwrap()[0].clone();
    assert_eq!(got.tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["find_notes", "save_note", "fetch_doc"]);
    let lists_after = s.methods().iter().filter(|m| *m == "tools/list").count();
    assert!(lists_after > lists_before, "no second tools/list on the wire");
}

#[test]
fn scrub_text_rules() {
    use brain_client::session::scrub_text;
    assert_eq!(scrub_text("a\u{0}b\u{202e}c\u{200b}d", 100, false), "abcd");
    assert_eq!(scrub_text("a\nb\tc", 100, true), "a\nb\tc");
    assert_eq!(scrub_text("a\nb\tc", 100, false), "abc");
    assert_eq!(scrub_text("abcdef", 3, false), "abc");
}
