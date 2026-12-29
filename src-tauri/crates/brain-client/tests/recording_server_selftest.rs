//! Plan 04-03 self-test: proves the RecordingServer captures raw bytes, its knobs work, three
//! servers are independent, rmcp can talk to it, and the discover edge cases behave as recorded.

mod support;

use std::time::{Duration, Instant};

use rmcp::{
    ServiceExt,
    model::{CallToolRequestParams, ProtocolVersion},
    service::{ClientLifecycleMode, ClientServiceExt},
    transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use serde_json::{Value, json};
use support::{
    install_ring, no_redirect_client,
    recording_server::{DiscoverMode, RecordingServer},
};

fn rpc(method: &str, id: u64, params: Value) -> String {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}).to_string()
}

async fn post(c: &reqwest::Client, url: &str, auth: Option<&str>, body: String) -> reqwest::Response {
    let mut r = c
        .post(url)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .body(body);
    if let Some(a) = auth {
        r = r.header("authorization", a);
    }
    r.send().await.unwrap()
}

fn transport(url: &str, tok: &str) -> StreamableHttpClientTransport<reqwest::Client> {
    StreamableHttpClientTransport::with_client(
        no_redirect_client(),
        StreamableHttpClientTransportConfig::with_uri(url.to_string()).auth_header(tok),
    )
}

fn auto() -> ClientLifecycleMode {
    ClientLifecycleMode::Auto {
        preferred_versions: vec![ProtocolVersion::LATEST],
        legacy_version: Some(ProtocolVersion::LATEST_WITH_INITIALIZE),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn selftest_captures_raw_authorization() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let c = no_redirect_client();
    post(&c, &s.url, Some("Bearer tokSELFTEST_exact"), rpc("tools/list", 1, json!({}))).await;
    post(&c, &s.url, None, rpc("tools/list", 2, json!({}))).await;
    let log = s.log();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].authorization(), Some("Bearer tokSELFTEST_exact"));
    assert_eq!(log[0].path, "/mcp");
    assert!(log[0].body.contains("tools/list"));
    assert_eq!(log[1].authorization(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn selftest_three_servers_independent() {
    let a = RecordingServer::start_named("A", "gbrain-capabilities").await;
    let b = RecordingServer::start_named("B", "gbrain-capabilities").await;
    let c3 = RecordingServer::start_named("C", "generic-capabilities").await;
    assert!(a.port != b.port && b.port != c3.port && a.port != c3.port);
    let c = no_redirect_client();
    post(&c, &a.url, Some("Bearer tokSELFTEST_A"), rpc("tools/list", 1, json!({}))).await;
    assert_eq!(a.log().len(), 1);
    assert!(b.log().is_empty());
    assert!(c3.log().is_empty());
    // independent knobs
    b.set_down(true);
    let ok = post(&c, &a.url, None, rpc("tools/list", 2, json!({}))).await;
    let down = post(&c, &b.url, None, rpc("tools/list", 3, json!({}))).await;
    assert!(ok.status().is_success());
    assert!(!down.status().is_success());
    // fixture-driven capabilities differ per server
    let ga: Value = ok.json().await.unwrap();
    let gc: Value =
        post(&c, &c3.url, None, rpc("tools/list", 4, json!({}))).await.json().await.unwrap();
    let names = |v: &Value| -> Vec<String> {
        v["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
    };
    assert!(names(&ga).contains(&"remember".to_string()));
    assert!(names(&gc).contains(&"find_notes".to_string()));
}

#[tokio::test(flavor = "multi_thread")]
async fn selftest_knobs() {
    let s = RecordingServer::start("gbrain-capabilities").await;
    let c = no_redirect_client();

    // require_bearer
    s.require_bearer("tokSELFTEST_ok");
    let r = post(&c, &s.url, None, rpc("tools/list", 1, json!({}))).await;
    assert_eq!(r.status(), 401);
    assert_eq!(r.headers()["www-authenticate"], "Bearer");
    let r = post(&c, &s.url, Some("Bearer tokSELFTEST_ok"), rpc("tools/list", 2, json!({}))).await;
    assert_eq!(r.status(), 200);

    // 307 (redirect target never reached)
    let target = RecordingServer::start("generic-capabilities").await;
    let red = RecordingServer::start("gbrain-capabilities").await;
    red.respond_307_to(&target.url);
    let r = post(&c, &red.url, Some("Bearer tokSELFTEST_x"), rpc("tools/list", 3, json!({}))).await;
    assert_eq!(r.status(), 307);
    assert_eq!(r.headers()["location"].to_str().unwrap(), target.url);
    assert!(target.log().is_empty());

    // down
    let d = RecordingServer::start("gbrain-capabilities").await;
    d.set_down(true);
    assert!(!post(&c, &d.url, None, rpc("tools/list", 4, json!({}))).await.status().is_success());
    assert_eq!(d.log().len(), 1, "down requests are still recorded");

    // slow
    let sl = RecordingServer::start("gbrain-capabilities").await;
    sl.slow(150);
    let t = Instant::now();
    post(&c, &sl.url, None, rpc("tools/list", 5, json!({}))).await;
    assert!(t.elapsed() >= Duration::from_millis(150));

    // dedup, tool_error, degraded, marker echo, search rows
    let k = RecordingServer::start_named("K", "gbrain-capabilities").await;
    k.dedup_by_request_id(true);
    let call = |id: u64, tool: &str, args: Value| rpc("tools/call", id, json!({"name":tool,"arguments":args}));
    let r1: Value = post(&c, &k.url, None, call(1, "remember", json!({"text":"MARK_one","request_id":"r1"})))
        .await.json().await.unwrap();
    let r2: Value = post(&c, &k.url, None, call(2, "remember", json!({"text":"MARK_two","request_id":"r1"})))
        .await.json().await.unwrap();
    assert_eq!(r1["result"], r2["result"]);
    assert_eq!(k.dedup_hits(), 1);
    assert!(r1["result"]["content"][0]["text"].as_str().unwrap().contains("MARK_one"));
    assert_eq!(r1["result"]["structuredContent"]["server"], "K");

    let s2: Value = post(&c, &k.url, None, call(3, "search", json!({"query":"MARK_s"}))).await.json().await.unwrap();
    assert_eq!(s2["result"]["structuredContent"]["rows"].as_array().unwrap().len(), 2);

    k.tool_error("recall");
    let e: Value = post(&c, &k.url, None, call(4, "recall", json!({"query":"q"}))).await.json().await.unwrap();
    assert_eq!(e["result"]["isError"], true);

    k.degraded_notice(true);
    let dg: Value = post(&c, &k.url, None, call(5, "query", json!({"query":"q"}))).await.json().await.unwrap();
    let blocks = dg["result"]["content"].as_array().unwrap();
    assert!(blocks.iter().any(|b| b["text"].as_str().unwrap_or("").contains("kind=degraded")));

    // calls() helper and list_changed counter
    let calls = k.calls();
    assert_eq!(calls[0].0, "remember");
    assert_eq!(calls[0].1["request_id"], "r1");
    k.notify_list_changed();
    assert_eq!(k.list_changed_count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn selftest_generic_fixture_resources_and_prompts() {
    let g = RecordingServer::start("generic-capabilities").await;
    let c = no_redirect_client();
    let init: Value = post(&c, &g.url, None, rpc("initialize", 1, json!({}))).await.json().await.unwrap();
    assert!(init["result"]["capabilities"]["resources"].is_object());
    assert!(init["result"]["capabilities"]["prompts"].is_object());
    let rs: Value = post(&c, &g.url, None, rpc("resources/list", 2, json!({}))).await.json().await.unwrap();
    assert_eq!(rs["result"]["resources"].as_array().unwrap().len(), 2);
    let rd: Value = post(&c, &g.url, None, rpc("resources/read", 3, json!({"uri":"doc://faq"}))).await.json().await.unwrap();
    assert!(rd["result"]["contents"][0]["text"].as_str().unwrap().contains("FAQ"));
    let pg: Value = post(&c, &g.url, None, rpc("prompts/get", 4, json!({"name":"triage"}))).await.json().await.unwrap();
    assert!(pg["result"]["messages"][0]["content"]["text"].as_str().unwrap().contains("action"));

    // gbrain-shaped has neither resources nor prompts capability
    let gb = RecordingServer::start("gbrain-capabilities").await;
    let init: Value = post(&c, &gb.url, None, rpc("initialize", 5, json!({}))).await.json().await.unwrap();
    assert!(init["result"]["capabilities"]["resources"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn selftest_rmcp_roundtrip() {
    install_ring();
    let s = RecordingServer::start("gbrain-capabilities").await;
    let svc = ().serve(transport(&s.url, "tokSELFTEST_rt")).await.expect("initialize");
    let tools = svc.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), 10);
    let r = svc
        .call_tool(CallToolRequestParams::new("recall").with_arguments(
            json!({"query":"MARK_rt"}).as_object().unwrap().clone(),
        ))
        .await
        .unwrap();
    assert!(!r.content.is_empty());
    let _ = svc.cancel().await;
    let m = s.methods();
    let pos = |n: &str| m.iter().position(|x| x == n).unwrap_or_else(|| panic!("{n} missing in {m:?}"));
    assert!(pos("initialize") < pos("notifications/initialized"));
    assert!(pos("notifications/initialized") < pos("tools/list"));
    for r in s.log().iter().filter(|r| r.method == "POST") {
        assert_eq!(r.authorization(), Some("Bearer tokSELFTEST_rt"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn selftest_auth_required_401() {
    install_ring();
    let s = RecordingServer::start("gbrain-capabilities").await;
    s.require_bearer("tokSELFTEST_right");
    let err = match ().serve(transport(&s.url, "tokSELFTEST_wrong")).await {
        Ok(_) => panic!("expected 401 failure"),
        Err(e) => e,
    };
    assert!(err.is_authorization_required(), "{err:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn selftest_discover_method_not_found_falls_back() {
    install_ring();
    let s = RecordingServer::start("gbrain-capabilities").await;
    let svc = ().serve_with_lifecycle(transport(&s.url, "tokSELFTEST_d"), auto()).await.unwrap();
    assert_eq!(svc.list_all_tools().await.unwrap().len(), 10);
    let m = s.methods();
    assert_eq!(&m[..3], ["server/discover", "initialize", "notifications/initialized"]);
    let _ = svc.cancel().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn selftest_discover_http_error_status() {
    install_ring();
    for code in [404u16, 500] {
        let s = RecordingServer::start("gbrain-capabilities").await;
        s.set_discover(DiscoverMode::HttpStatus(code));
        let t = Instant::now();
        let res = ().serve_with_lifecycle(transport(&s.url, "tokSELFTEST_d"), auto()).await;
        let took = t.elapsed();
        println!("discover HTTP {code}: ok={} took_ms={} methods={:?}", res.is_ok(), took.as_millis(), s.methods());
        assert!(took < Duration::from_secs(9), "must not wait for the discover timeout");
        assert_eq!(s.methods()[0], "server/discover");
        if let Ok(svc) = res {
            let _ = svc.cancel().await;
        }
    }
}

/// FINDING (04-03): against a server whose `server/discover` never answers, rmcp 3.7.0 Auto does
/// NOT return within its documented ~10 s; the connect future is still pending after 25 s. The
/// production connect path (04-12) MUST therefore wrap `serve_with_lifecycle` in its own
/// `tokio::time::timeout`, and a brain can pin `lifecycle = initialize` to avoid discover.
#[tokio::test(flavor = "multi_thread")]
async fn selftest_discover_hang_needs_caller_timeout() {
    install_ring();
    let s = RecordingServer::start("gbrain-capabilities").await;
    s.set_discover(DiscoverMode::Hang);
    let t = Instant::now();
    let fut = ().serve_with_lifecycle(transport(&s.url, "tokSELFTEST_h"), auto());
    let res = tokio::time::timeout(Duration::from_secs(25), fut).await;
    println!("discover hang: returned={} took_ms={} methods={:?}", res.is_ok(), t.elapsed().as_millis(), s.methods());
    assert_eq!(s.methods(), ["server/discover"], "hang case only ever saw discover");
    // Whether or not rmcp eventually gives up, the caller never needs to wait unboundedly.
    if let Ok(Ok(svc)) = res {
        let _ = svc.cancel().await;
    }
    // Pinning Initialize skips discover entirely and connects instantly against the same server.
    let t = Instant::now();
    let svc = ().serve_with_lifecycle(transport(&s.url, "tokSELFTEST_h"), ClientLifecycleMode::Initialize)
        .await
        .expect("Initialize avoids the hanging discover");
    assert!(t.elapsed() < Duration::from_secs(2));
    let _ = svc.cancel().await;
}
