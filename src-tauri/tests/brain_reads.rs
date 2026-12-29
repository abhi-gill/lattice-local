//! Plan 04-16: brain_search / brain_recall over the command surface against the wire mock
//! (BRAIN-05, BRAIN-06, BRAIN-10): event order, attribution, stale fallback, refusals.
mod support;

use serde_json::Value;
use support::iso_app::IsoApp;
use support::recording_server::RecordingServer;

const FX: &str = "gbrain-capabilities";
const TOK: &str = "tokREADS_CANARY_77";

fn kinds(ev: &[Value]) -> Vec<String> {
    ev.iter().map(|e| e["kind"].as_str().unwrap().to_string()).collect()
}

async fn rig(scopes: &[&str]) -> (RecordingServer, IsoApp, String) {
    let s = RecordingServer::start_named("A", FX).await;
    let app = IsoApp::new(&[&s]).await;
    let id = app.add_brain("alpha", &s.url, scopes, true).await;
    app.set_credential(&id, TOK).await;
    (s, app, id)
}

fn tools(s: &RecordingServer) -> Vec<String> {
    s.calls().into_iter().map(|(t, _)| t).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn search_streams_start_batch_braindone_done_in_order() {
    let (s, app, id) = rig(&["read", "write"]).await;
    let ev = app.search(&[&id], "needle").await;
    assert_eq!(kinds(&ev), ["start", "batch", "brainDone", "done"], "{ev:?}");
    let items = ev[1]["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    for (i, it) in items.iter().enumerate() {
        assert_eq!(it["brainId"], id.as_str());
        assert_eq!(it["brainName"], "alpha");
        assert_eq!(it["rank"], i as u64 + 1);
        assert_eq!(it["stale"], false);
    }
    assert_eq!(ev[2]["ok"], true);
    assert_eq!(ev[2]["stale"], false);
    assert_eq!(ev[2]["degraded"], false);
    assert!(ev[2]["error"].is_null());
    assert_eq!(ev[0]["id"], ev[3]["id"]);
    assert!(!serde_json::to_string(&ev).unwrap().contains(TOK));
    assert!(tools(&s).contains(&"search".to_string()));
}

#[tokio::test(flavor = "multi_thread")]
async fn recall_is_a_distinct_tool_and_kind() {
    let (s, app, id) = rig(&["read"]).await;
    let a = app.search(&[&id], "same-q").await;
    let b = app.recall(&[&id], "same-q").await;
    assert_eq!(kinds(&b), ["start", "batch", "brainDone", "done"], "{b:?}");
    assert_eq!(a[1]["items"][0]["kind"], "search");
    assert_eq!(b[1]["items"][0]["kind"], "fact");
    let t = tools(&s);
    assert!(t.contains(&"search".to_string()) && t.contains(&"recall".to_string()), "{t:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn offline_run_returns_stale_rows() {
    let (s, app, id) = rig(&["read"]).await;
    let fresh = app.search(&[&id], "cached").await;
    assert_eq!(fresh[2]["stale"], false);
    s.set_down(true);
    let ev = app.search(&[&id], "cached").await;
    assert_eq!(kinds(&ev), ["start", "batch", "brainDone", "done"], "{ev:?}");
    assert_eq!(ev[2]["ok"], true);
    assert_eq!(ev[2]["stale"], true);
    assert!(ev[1]["items"].as_array().unwrap().iter().all(|i| i["stale"] == true));
    // never seen while up: nothing to serve, reported as an offline error
    let miss = app.search(&[&id], "never-cached").await;
    assert_eq!(kinds(&miss), ["start", "brainDone", "done"], "{miss:?}");
    assert_eq!(miss[1]["ok"], false);
    assert_eq!(miss[1]["error"], "[brain/offline]");
    // back up: fresh again
    s.set_down(false);
    let back = app.search(&[&id], "cached").await;
    assert_eq!(back[2]["stale"], false, "{back:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn degraded_result_is_flagged_and_not_served_later() {
    let (s, app, id) = rig(&["read"]).await;
    s.degraded_notice(true);
    let ev = app.search(&[&id], "thin").await;
    assert_eq!(ev[2]["degraded"], true, "{ev:?}");
    s.degraded_notice(false);
    s.set_down(true);
    let again = app.search(&[&id], "thin").await;
    assert_eq!(again[1]["error"], "[brain/offline]", "degraded result was cached: {again:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn tool_error_is_reported_as_error() {
    let (s, app, id) = rig(&["read"]).await;
    s.tool_error("search");
    let ev = app.search(&[&id], "boom").await;
    assert_eq!(kinds(&ev), ["start", "brainDone", "done"], "{ev:?}");
    assert_eq!(ev[1]["ok"], false);
    assert_eq!(ev[1]["error"], "[brain/invalid]");
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_id_refused_before_any_event() {
    let (s, app, _id) = rig(&["read"]).await;
    s.clear_log();
    let ev = app.read_call(true, vec!["no-such-brain".into()], "q").await;
    assert_eq!(kinds(&ev), ["refused"]);
    assert!(ev[0]["error"].as_str().unwrap().starts_with("[brain/unknown]"), "{ev:?}");
    assert!(s.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_read_scope_reports_scope_zero_network() {
    let (s, app, id) = rig(&["write"]).await;
    s.clear_log();
    for search in [true, false] {
        let ev = app.read_call(search, vec![id.clone()], "q").await;
        assert_eq!(kinds(&ev), ["start", "brainDone", "done"], "{ev:?}");
        assert_eq!(ev[1]["ok"], false);
        assert_eq!(ev[1]["error"], "[brain/scope]", "{ev:?}");
    }
    assert!(s.log().is_empty(), "network traffic for a read without scope");
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_id_lists_are_refused_and_duplicates_collapse() {
    let (s, app, id) = rig(&["read"]).await;
    s.clear_log();
    let nine: Vec<String> = (0..9).map(|i| format!("b{i}")).collect();
    for ids in [vec![], nine] {
        let ev = app.read_call(true, ids, "q").await;
        assert_eq!(kinds(&ev), ["refused"]);
        assert!(ev[0]["error"].as_str().unwrap().starts_with("[brain/invalid]"), "{ev:?}");
    }
    assert!(s.log().is_empty());
    // the same id twice is one brain, read once
    let ev = app.read_call(true, vec![id.clone(), id.clone()], "q").await;
    assert_eq!(kinds(&ev), ["start", "batch", "brainDone", "done"], "{ev:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn two_brain_search_attributes_each_row() {
    let a = RecordingServer::start_named("A", FX).await;
    let b = RecordingServer::start_named("B", FX).await;
    let app = IsoApp::new(&[&a, &b]).await;
    let ia = app.add_brain("alpha", &a.url, &["read"], true).await;
    let ib = app.add_brain("beta", &b.url, &["read"], true).await;
    app.set_credential(&ia, "tokAAA_CANARY").await;
    app.set_credential(&ib, "tokBBB_CANARY").await;
    let ev = app.search(&[&ia, &ib], "q").await;
    assert_eq!(ev.iter().filter(|e| e["kind"] == "done").count(), 1);
    assert_eq!(ev.last().unwrap()["kind"], "done");
    for (id, name, tag) in [(&ia, "alpha", 'A'), (&ib, "beta", 'B')] {
        let rows: Vec<&Value> = ev
            .iter()
            .filter(|e| e["kind"] == "batch" && e["brainId"] == id.as_str())
            .flat_map(|e| e["items"].as_array().unwrap())
            .collect();
        assert!(!rows.is_empty(), "no rows for {name}: {ev:?}");
        for r in rows {
            assert_eq!(r["brainId"], id.as_str());
            assert_eq!(r["brainName"], name);
            assert!(r["id"].as_str().unwrap().starts_with(tag), "row from the wrong brain: {r}");
        }
        let done = ev.iter().find(|e| e["kind"] == "brainDone" && e["brainId"] == id.as_str()).unwrap();
        assert_eq!(done["ok"], true);
    }
    // each server saw only its own credential
    for (srv, tok, other) in [(&a, "tokAAA_CANARY", "tokBBB_CANARY"), (&b, "tokBBB_CANARY", "tokAAA_CANARY")] {
        for r in srv.log() {
            if let Some(h) = r.authorization() {
                assert_eq!(h, format!("Bearer {tok}"));
            }
            assert!(!r.body.contains(other));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn scope_missing_brain_reports_and_others_succeed() {
    let a = RecordingServer::start_named("A", FX).await;
    let b = RecordingServer::start_named("B", FX).await;
    let app = IsoApp::new(&[&a, &b]).await;
    let ia = app.add_brain("alpha", &a.url, &["read"], true).await;
    let ib = app.add_brain("beta", &b.url, &["write"], true).await;
    app.set_credential(&ia, "tokAAA_CANARY").await;
    app.set_credential(&ib, "tokBBB_CANARY").await;
    let ev = app.search(&[&ia, &ib], "q").await;
    let done = |id: &str| ev.iter().find(|e| e["kind"] == "brainDone" && e["brainId"] == id).unwrap().clone();
    assert_eq!(done(&ia)["ok"], true, "{ev:?}");
    assert_eq!(done(&ib)["ok"], false);
    assert_eq!(done(&ib)["error"], "[brain/scope]");
    assert!(b.log().is_empty(), "scope-less brain was contacted");
    assert_eq!(ev.iter().filter(|e| e["kind"] == "done").count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn offline_brain_does_not_block_the_other() {
    let a = RecordingServer::start_named("A", FX).await;
    let b = RecordingServer::start_named("B", FX).await;
    let app = IsoApp::new(&[&a, &b]).await;
    let ia = app.add_brain("alpha", &a.url, &["read"], true).await;
    let ib = app.add_brain("beta", &b.url, &["read"], true).await;
    app.set_credential(&ia, "tokAAA_CANARY").await;
    app.set_credential(&ib, "tokBBB_CANARY").await;
    b.set_down(true);
    let ev = app.search(&[&ia, &ib], "q").await;
    let done = |id: &str| ev.iter().find(|e| e["kind"] == "brainDone" && e["brainId"] == id).unwrap().clone();
    assert_eq!(done(&ia)["ok"], true, "{ev:?}");
    assert_eq!(done(&ib)["ok"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_search_ends_stream() {
    let a = RecordingServer::start_named("A", FX).await;
    let b = RecordingServer::start_named("B", FX).await;
    let app = IsoApp::new(&[&a, &b]).await;
    let ia = app.add_brain("alpha", &a.url, &["read"], true).await;
    let ib = app.add_brain("beta", &b.url, &["read"], true).await;
    app.set_credential(&ia, "tokAAA_CANARY").await;
    app.set_credential(&ib, "tokBBB_CANARY").await;
    app.connect(&ia).await.unwrap();
    app.connect(&ib).await.unwrap();
    a.slow(8000);
    b.slow(8000);
    let t = std::time::Instant::now();
    let ev = app.read_call_cancel(true, vec![ia.clone(), ib.clone()], "q", Some(std::time::Duration::from_millis(200))).await;
    assert!(t.elapsed() < std::time::Duration::from_secs(5), "cancel did not stop the stream");
    assert_eq!(ev.iter().filter(|e| e["kind"] == "done").count(), 1, "{ev:?}");
    for id in [&ia, &ib] {
        let d = ev.iter().find(|e| e["kind"] == "brainDone" && e["brainId"] == id.as_str()).unwrap();
        assert_eq!(d["ok"], false);
        assert_eq!(d["error"], "[brain/cancelled]");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_unknown_search_is_noop() {
    let (_s, app, _id) = rig(&["read"]).await;
    app.invoke_raw("brain_search_cancel", serde_json::json!({"searchId": 987654})).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn unmapped_slot_reports_slot_without_a_call() {
    let s = RecordingServer::start_named("G", "generic-capabilities").await;
    let app = IsoApp::new(&[&s]).await;
    let id = app.add_brain("gen", &s.url, &["read"], true).await;
    app.set_credential(&id, TOK).await;
    app.connect(&id).await.unwrap();
    let prof = app.capabilities(&id).await.unwrap();
    let recall = prof["slots"].as_array().unwrap().iter().find(|x| x["slot"] == "recall").unwrap().clone();
    assert!(recall["tool"].is_null(), "generic fixture is expected to have no recall tool: {recall}");
    s.clear_log();
    let ev = app.recall(&[&id], "q").await;
    assert_eq!(kinds(&ev), ["start", "brainDone", "done"], "{ev:?}");
    assert_eq!(ev[1]["ok"], false);
    assert_eq!(ev[1]["error"], "[brain/slot]", "{ev:?}");
    assert!(s.calls().is_empty(), "a tool was called for an unmapped slot");
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_query_refused_before_streaming() {
    let (s, app, id) = rig(&["read"]).await;
    s.clear_log();
    for q in ["", "a\u{0000}b"] {
        let ev = app.read_call(true, vec![id.clone()], q).await;
        assert_eq!(kinds(&ev), ["refused"]);
    }
    assert!(s.log().is_empty());
}

// ---- pages and skills (plan 04-18) ------------------------------------------------------------

async fn generic_rig(name: &str, scopes: &[&str]) -> (RecordingServer, IsoApp, String) {
    let s = RecordingServer::start_named(name, "generic-capabilities").await;
    let app = IsoApp::new(&[&s]).await;
    let id = app.add_brain("gen", &s.url, scopes, true).await;
    app.set_credential(&id, TOK).await;
    (s, app, id)
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_list_without_list_slot_is_invalid() {
    let (s, app, id) = rig(&["read"]).await;
    app.connect(&id).await.unwrap();
    s.clear_log();
    let e = app.pages_list(&id, None).await.unwrap_err();
    assert!(e.starts_with("[brain/invalid]"), "{e}");
    assert!(s.calls().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_browse_and_open_on_generic_brain() {
    let (s, app, id) = generic_rig("G", &["read"]).await;
    let list = app.pages_list(&id, None).await.unwrap();
    let ids: Vec<&str> = list["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["doc://handbook", "doc://faq"]);
    assert_eq!(list["stale"], false);
    s.clear_log();
    let page = app.page_get(&id, "doc://handbook").await.unwrap();
    assert_eq!(page["id"], "doc://handbook");
    assert!(!page["body"].as_str().unwrap().is_empty());
    assert_eq!(page["stale"], false);
    // offline: the list and the page come back from the cache, flagged stale
    s.set_down(true);
    let list = app.pages_list(&id, None).await.unwrap();
    assert_eq!(list["stale"], true);
    let page = app.page_get(&id, "doc://handbook").await.unwrap();
    assert_eq!(page["stale"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn page_id_only_goes_to_its_own_brain() {
    let a = RecordingServer::start_named("A", FX).await;
    let b = RecordingServer::start_named("B", "generic-capabilities").await;
    let app = IsoApp::new(&[&a, &b]).await;
    let ia = app.add_brain("alpha", &a.url, &["read"], true).await;
    let ib = app.add_brain("beta", &b.url, &["read"], true).await;
    app.set_credential(&ia, TOK).await;
    app.set_credential(&ib, TOK).await;
    app.connect(&ia).await.unwrap();
    app.connect(&ib).await.unwrap();
    a.clear_log();
    b.clear_log();
    // a page uri that exists only on brain A's side, opened through brain B's id
    let _ = app.page_get(&ib, "people/only-on-alpha").await;
    assert!(a.log().is_empty(), "brain A saw a request for brain B's page read");
    let b_calls: Vec<_> = b.calls();
    assert_eq!(b_calls.len(), 1);
    assert_eq!(b_calls[0].1["doc_id"], "people/only-on-alpha");
}

#[tokio::test(flavor = "multi_thread")]
async fn page_id_with_control_char_refused_before_any_request() {
    let (s, app, id) = generic_rig("G", &["read"]).await;
    app.connect(&id).await.unwrap();
    s.clear_log();
    for bad in ["", "a\u{0000}b", "line\nbreak", &"x".repeat(2049)] {
        let e = app.page_get(&id, bad).await.unwrap_err();
        assert!(e.starts_with("[brain/invalid]"), "{e}");
        let e = app.skill_get(&id, bad).await.unwrap_err();
        assert!(e.starts_with("[brain/invalid]"), "{e}");
    }
    assert!(s.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_and_skills_need_read_scope_zero_network() {
    let (s, app, id) = generic_rig("G", &["write"]).await;
    app.connect(&id).await.unwrap();
    s.clear_log();
    for e in [
        app.pages_list(&id, None).await.unwrap_err(),
        app.page_get(&id, "doc://faq").await.unwrap_err(),
        app.skills_list(&id).await.unwrap_err(),
        app.skill_get(&id, "summarize").await.unwrap_err(),
    ] {
        assert!(e.starts_with("[brain/scope]"), "{e}");
    }
    assert!(s.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn skills_list_and_get_through_prompts() {
    let (s, app, id) = generic_rig("G", &["read"]).await;
    let list = app.skills_list(&id).await.unwrap();
    let ids: Vec<&str> = list.as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["summarize", "triage"]);
    s.clear_log();
    let sk = app.skill_get(&id, "triage").await.unwrap();
    assert_eq!(sk["body"], "Decide whether this item needs action.");
    // read-only: no tool is ever called for a skill
    assert!(s.calls().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn skills_without_a_source_are_invalid() {
    let (s, app, id) = rig(&["read"]).await;
    app.connect(&id).await.unwrap();
    s.clear_log();
    let e = app.skills_list(&id).await.unwrap_err();
    assert!(e.starts_with("[brain/invalid]"), "{e}");
    assert!(s.calls().is_empty());
}
