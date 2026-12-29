//! Plan 04-21: explicit remember to exactly one brain, over the real command surface (BRAIN-07, D-06).
mod support;

use serde_json::json;
use support::iso_app::IsoApp;
use support::recording_server::RecordingServer;

async fn one(fixture: &str, scopes: &[&str]) -> (RecordingServer, IsoApp, String) {
    let s = RecordingServer::start_named("S", fixture).await;
    let app = IsoApp::new(&[&s]).await;
    let id = app.add_brain("alpha", &s.url, scopes, true).await;
    app.set_credential(&id, "tok_remember_test").await;
    (s, app, id)
}

fn remember_calls(s: &RecordingServer, tool: &str) -> Vec<serde_json::Value> {
    s.calls().into_iter().filter(|(t, _)| t == tool).map(|(_, a)| a).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn remember_reaches_only_target_server_once() {
    let (s, app, id) = one("gbrain-capabilities", &["read", "write"]).await;
    let other = RecordingServer::start_named("O", "gbrain-capabilities").await;
    let r = app.remember(&id, "the-note-text").await.unwrap();
    assert_eq!(r["state"], "pending", "the receipt is issued at queue time");
    let calls = remember_calls(&s, "remember");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0]["text"], "the-note-text");
    let q = app.queue_list(&id).await;
    assert_eq!(calls[0]["request_id"], q[0]["clientRequestId"], "declared idempotency property carries the queue key");
    assert!(other.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn receipt_names_brain() {
    let (_s, app, id) = one("gbrain-capabilities", &["read", "write"]).await;
    let r = app.remember(&id, "n").await.unwrap();
    assert_eq!(r["brainId"], id.as_str());
    assert_eq!(r["brainName"], "alpha");
    let q = app.queue_list(&id).await;
    assert_eq!(q.len(), 1);
    assert_eq!(q[0]["id"], r["queueId"]);
    assert_eq!(q[0]["state"], "sent");
    assert_eq!(q[0]["brainId"], id.as_str());
    assert_eq!(q[0]["preview"], "n");
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_scope_zero_network() {
    let (s, app, id) = one("gbrain-capabilities", &["read"]).await;
    app.connect(&id).await.unwrap();
    s.clear_log();
    let e = app.remember(&id, "x").await.unwrap_err();
    assert!(e.starts_with("[brain/scope]"), "{e}");
    assert!(s.log().is_empty());
    assert!(app.queue_list(&id).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn suggested_only_generic_brain_refused() {
    let (s, app, id) = one("generic-capabilities", &["read", "write"]).await;
    app.connect(&id).await.unwrap();
    s.clear_log();
    let e = app.remember_nowait(&id, "x").await.unwrap_err();
    assert!(e.starts_with("[brain/invalid]"), "{e}");
    assert!(s.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn confirmed_override_on_generic_brain_sends_no_extra_key() {
    let (s, app, id) = one("generic-capabilities", &["read", "write"]).await;
    app.connect(&id).await.unwrap();
    app.slot_set(&id, "remember", Some("save_note"), true).await.unwrap();
    app.remember_nowait(&id, "generic body").await.unwrap();
    for _ in 0..200 {
        if app.queue_list(&id).await[0]["state"] == "sent" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(remember_calls(&s, "save_note"), [json!({"content": "generic body"})]);
}

#[tokio::test(flavor = "multi_thread")]
async fn fan_out_inputs_rejected_on_the_wire() {
    let (s, app, id) = one("gbrain-capabilities", &["read", "write"]).await;
    app.connect(&id).await.unwrap();
    s.clear_log();
    for bad in [json!(["a", "b"]), json!("*"), json!("all"), json!(""), json!(format!("{id},{id}"))] {
        let e = app.invoke_raw("brain_remember", json!({"brainId": bad, "text": "t"})).await.unwrap_err();
        assert!(!e.starts_with("[brain/not_implemented]"), "{e}");
    }
    assert!(s.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn tool_error_is_failed_not_retried() {
    let (s, app, id) = one("gbrain-capabilities", &["read", "write"]).await;
    s.tool_error("remember");
    app.remember(&id, "boom").await.unwrap();
    let q = app.queue_list(&id).await;
    assert_eq!(q[0]["state"], "failed");
    assert_eq!(q[0]["lastError"], "tool_error");
    assert_eq!(remember_calls(&s, "remember").len(), 1);
}
