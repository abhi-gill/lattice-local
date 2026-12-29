//! Plan 04-22: offline use and durable per-brain replay, over the real command surface (BRAIN-10).
mod support;

use serde_json::json;
use std::future::Future;
use std::time::Duration;
use support::iso_app::{IsoApp, IsoOpts};
use support::recording_server::RecordingServer;

const FX: &str = "gbrain-capabilities";

async fn until<F, Fut>(what: &str, mut f: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    for _ in 0..400 {
        if f().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    panic!("timed out waiting for: {what}");
}

fn count(s: &RecordingServer, marker: &str) -> usize {
    s.log().iter().filter(|r| r.body.contains(marker)).count()
}

async fn states(app: &IsoApp, id: &str) -> Vec<String> {
    app.queue_list(id).await.iter().map(|i| i["state"].as_str().unwrap().to_string()).collect()
}

async fn health(app: &IsoApp, id: &str) -> String {
    let v = app.invoke_raw("brain_list", json!({})).await.unwrap();
    v.as_array().unwrap().iter().find(|b| b["id"] == id).unwrap()["health"].as_str().unwrap().to_string()
}

async fn one_brain(opts: IsoOpts) -> (RecordingServer, IsoApp, String) {
    let s = RecordingServer::start_named("S", FX).await;
    let app = IsoApp::new_with(&[&s], opts).await;
    let id = app.add_brain("alpha", &s.url, &["read", "write"], true).await;
    app.set_credential(&id, "tok_offline_test").await;
    (s, app, id)
}

#[tokio::test(flavor = "multi_thread")]
async fn remember_while_down_queues_then_delivers_and_health_flips() {
    let (s, app, id) = one_brain(IsoOpts::default()).await;
    app.connect(&id).await.unwrap();
    assert_eq!(health(&app, &id).await, "connected");
    s.set_down(true);
    let r = app.remember_queued(&id, "NOTE-1").await.unwrap();
    assert_eq!(r["state"], "pending");
    app.remember_queued(&id, "NOTE-2").await.unwrap();
    until("health offline", || async { health(&app, &id).await == "offline" }).await;
    assert!(states(&app, &id).await.iter().all(|s| s == "pending"), "nothing is lost while down");

    s.clear_log();
    s.set_down(false);
    until("both delivered", || async { states(&app, &id).await == ["sent", "sent"] }).await;
    assert_eq!((count(&s, "NOTE-1"), count(&s, "NOTE-2")), (1, 1), "each delivered exactly once");
    // delivered in queue order
    let order: Vec<String> = s.calls().iter().filter_map(|(_, a)| a["text"].as_str().map(str::to_string)).collect();
    assert_eq!(order, ["NOTE-1", "NOTE-2"]);
    until("health connected", || async { health(&app, &id).await == "connected" }).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn reads_serve_stale_cache_while_writes_queue() {
    let (s, app, id) = one_brain(IsoOpts::default()).await;
    let live = app.search(&[&id], "offline-q").await;
    assert!(live.iter().any(|e| e["kind"] == "batch"));
    s.set_down(true);
    let stale = app.search(&[&id], "offline-q").await;
    let done = stale.iter().find(|e| e["kind"] == "brainDone").unwrap();
    assert_eq!((done["ok"].clone(), done["stale"].clone()), (json!(true), json!(true)), "{stale:?}");
    app.remember_queued(&id, "WHILE-STALE").await.unwrap();
    assert_eq!(states(&app, &id).await.len(), 1);
    s.set_down(false);
    until("delivered", || async { states(&app, &id).await == ["sent"] }).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn queue_survives_restart_and_marks_uncertain() {
    let a_srv = RecordingServer::start_named("A", FX).await;
    let g_srv = RecordingServer::start_named("G", "generic-capabilities").await;
    let app = IsoApp::new(&[&a_srv, &g_srv]).await;
    let a = app.add_brain("a", &a_srv.url, &["read", "write"], true).await;
    let g = app.add_brain("g", &g_srv.url, &["read", "write"], true).await;
    for id in [&a, &g] {
        app.set_credential(id, "tok_restart").await;
        app.connect(id).await.unwrap();
    }
    app.slot_set(&g, "remember", Some("save_note"), true).await.unwrap();

    // 1. A pending item survives a restart and is delivered after it with no user action.
    a_srv.set_down(true);
    app.remember_queued(&a, "SURVIVOR").await.unwrap();
    until("first attempt", || async { app.outbox_rows(&a).first().is_some_and(|r| r.1 == "pending" && r.3 >= 1) }).await;
    let app = app.restart().await;
    assert_eq!(states(&app, &a).await, ["pending"]);
    a_srv.clear_log();
    a_srv.set_down(false);
    until("delivered after restart", || async { states(&app, &a).await == ["sent"] }).await;
    assert_eq!(count(&a_srv, "SURVIVOR"), 1);

    // 2. A row left in `sending` by a crash is `uncertain` after restart; with no key it is not resent.
    app.connect(&g).await.unwrap();
    app.remember_nowait(&g, "NO-KEY").await.unwrap();
    until("sent", || async { states(&app, &g).await == ["sent"] }).await;
    app.kill_mid_sending(&g).await;
    let app = app.restart().await;
    assert_eq!(states(&app, &g).await, ["uncertain"]);
    app.connect(&g).await.unwrap();
    let _ = app.queue_flush(&g).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(count(&g_srv, "NO-KEY"), 1, "no automatic resend without an idempotency key");
    assert_eq!(states(&app, &g).await, ["uncertain"]);
    // The explicit Retry is the user's decision.
    let qid = app.queue_list(&g).await[0]["id"].as_i64().unwrap();
    app.invoke_raw("brain_queue_retry", json!({"brainId": g, "queueId": qid})).await.unwrap();
    until("retried", || async { states(&app, &g).await == ["sent"] }).await;
    assert_eq!(count(&g_srv, "NO-KEY"), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn held_retry_requires_confirmation() {
    for confirm in [false, true] {
        let old = RecordingServer::start_named("OLD", FX).await;
        let new = RecordingServer::start_named("NEW", FX).await;
        let opts = IsoOpts { confirm, ..IsoOpts::default() };
        let app = IsoApp::new_with(&[&old, &new], opts).await;
        let id = app.add_brain("alpha", &old.url, &["read", "write"], true).await;
        app.set_credential(&id, "tok_held").await;
        app.connect(&id).await.unwrap();
        old.set_down(true);
        app.remember_queued(&id, "HELD-NOTE").await.unwrap();
        until("attempted", || async { app.outbox_rows(&id).first().is_some_and(|r| r.1 == "pending" && r.3 >= 1) }).await;
        // The owner edits the server address: the queued note must not follow the credential-less edit.
        app.update_endpoint(&id, &new.url).await;
        assert_eq!(states(&app, &id).await, ["held"]);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(count(&new, "HELD-NOTE"), 0, "a held note is never delivered automatically");
        let qid = app.queue_list(&id).await[0]["id"].as_i64().unwrap();

        let r = app.invoke_raw("brain_queue_retry", json!({"brainId": id, "queueId": qid})).await;
        if !confirm {
            let e = r.unwrap_err();
            assert!(e.starts_with("[brain/invalid]"), "{e}");
            assert_eq!(states(&app, &id).await, ["held"]);
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(count(&new, "HELD-NOTE"), 0);
        } else {
            r.unwrap();
            // The origin changed, so the credential was purged: the queue waits for a new one.
            until("paused for auth", || async { states(&app, &id).await == ["blocked_auth"] }).await;
            assert_eq!(count(&new, "HELD-NOTE"), 0);
            app.set_credential(&id, "tok_for_new_server").await;
            app.connect(&id).await.unwrap();
            until("delivered to the new server", || async { states(&app, &id).await == ["sent"] }).await;
            assert_eq!(count(&new, "HELD-NOTE"), 1);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn blocked_auth_pauses_and_resumes_after_credential() {
    let (s, app, id) = one_brain(IsoOpts::default()).await;
    app.connect(&id).await.unwrap();
    s.require_bearer("rotated-credential");
    app.remember_queued(&id, "AUTH-NOTE").await.unwrap();
    until("blocked_auth", || async { states(&app, &id).await == ["blocked_auth"] }).await;
    assert_eq!(app.outbox_rows(&id)[0].3, 0, "a rejected credential must not burn attempts");
    assert_eq!(health(&app, &id).await, "authRequired");
    let before = s.log().len();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(s.log().len(), before, "a paused queue does not hammer the server");

    app.set_credential(&id, "rotated-credential").await;
    app.connect(&id).await.unwrap();
    until("delivered", || async { states(&app, &id).await == ["sent"] }).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn queue_ops_scoped_to_brain() {
    let sa = RecordingServer::start_named("A", FX).await;
    let sb = RecordingServer::start_named("B", FX).await;
    let app = IsoApp::new(&[&sa, &sb]).await;
    let a = app.add_brain("a", &sa.url, &["read", "write"], true).await;
    let b = app.add_brain("b", &sb.url, &["read", "write"], true).await;
    for id in [&a, &b] {
        app.set_credential(id, "tok_scoped").await;
        app.connect(id).await.unwrap();
    }
    // a: one failed item (tool error). b: two pending items (server down).
    sa.tool_error("remember");
    app.remember_queued(&a, "A-FAILED").await.unwrap();
    sb.set_down(true);
    app.remember_queued(&b, "B-ONE").await.unwrap();
    app.remember_queued(&b, "B-TWO").await.unwrap();
    until("a failed", || async { states(&app, &a).await == ["failed"] }).await;
    let (a_id, b_ids): (i64, Vec<i64>) = (
        app.queue_list(&a).await[0]["id"].as_i64().unwrap(),
        app.queue_list(&b).await.iter().map(|i| i["id"].as_i64().unwrap()).collect(),
    );
    assert_eq!(b_ids.len(), 2);

    // b's row ids overlap a's (both start at 1): an op names a brain AND an id, never just an id.
    let before_a = app.queue_list(&a).await;
    let e = app.invoke_raw("brain_queue_retry", json!({"brainId": b, "queueId": b_ids[0]})).await.unwrap_err();
    assert!(e.starts_with("[brain/invalid]"), "a pending item cannot be retried: {e}");
    app.invoke_raw("brain_queue_discard", json!({"brainId": b, "queueId": b_ids[0]})).await.unwrap();
    assert_eq!(app.queue_list(&b).await.len(), 1);
    assert_eq!(app.queue_list(&a).await, before_a, "a's queue is untouched by b's discard");
    let e = app.invoke_raw("brain_queue_discard", json!({"brainId": b, "queueId": 9999})).await.unwrap_err();
    assert!(e.starts_with("[brain/invalid]"), "{e}");

    // Malformed ids are refused before any store access.
    for bad in ["*", "all", "", "a,b"] {
        let e = app.invoke_raw("brain_queue_discard", json!({"brainId": bad, "queueId": 1})).await;
        assert!(e.is_err(), "discard({bad:?}) accepted");
        let e = app.invoke_raw("brain_queue_retry", json!({"brainId": bad, "queueId": 1})).await;
        assert!(e.is_err(), "retry({bad:?}) accepted");
    }
    assert_eq!(app.queue_list(&a).await, before_a);

    // Discard of a's failed item removes only a's row; b's remaining item stays.
    app.invoke_raw("brain_queue_discard", json!({"brainId": a, "queueId": a_id})).await.unwrap();
    assert!(app.queue_list(&a).await.is_empty());
    assert_eq!(app.queue_list(&b).await.len(), 1);
    // B's server only ever saw B's notes.
    assert_eq!(count(&sb, "A-FAILED"), 0);
}
