//! Phase 4 exit gate (BRAIN-11): two-brain isolation, written RED first (plan 04-04).
//!
//! Marking: these tests carry no skip attribute. Every `IsoApp` body is `unimplemented!("04-NN: ...")`,
//! so each test panics naming the plan that turns it green. The suite is therefore runnable and
//! red; it can never be falsely green. T-ISO-13 (UI) lives in vitest (04-23), T-ISO-14 (static
//! audit) in scripts/audit-brain-isolation.mjs (04-26).
mod support;

use serde_json::json;
use support::iso_app::IsoApp;
use support::recording_server::{Recorded, RecordingServer};

const FX: &str = "gbrain-capabilities";

fn rand_suffix() -> String {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{n:x}")
}

struct World {
    a: RecordingServer,
    b: RecordingServer,
    c: RecordingServer,
    tok_a: String,
    tok_b: String,
}

impl World {
    async fn new() -> World {
        let s = rand_suffix();
        World {
            a: RecordingServer::start_named("A", FX).await,
            b: RecordingServer::start_named("B", FX).await,
            c: RecordingServer::start_named("C", FX).await,
            tok_a: format!("tokA_CANARY_{s}"),
            tok_b: format!("tokB_CANARY_{s}"),
        }
    }

    async fn app(&self) -> (IsoApp, String, String) {
        let app = IsoApp::new(&[&self.a, &self.b, &self.c]).await;
        let a = app.add_brain("a", &self.a.url, &["read", "write"], true).await;
        let b = app.add_brain("b", &self.b.url, &["read", "write"], true).await;
        app.set_credential(&a, &self.tok_a).await;
        app.set_credential(&b, &self.tok_b).await;
        (app, a, b)
    }
}

fn blob(r: &Recorded) -> String {
    let hdrs: Vec<String> = r.headers.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    format!("{} {}?{} {} {}", r.method, r.path, r.query, hdrs.join("\n"), r.body)
}

fn all_auth(s: &RecordingServer) -> Vec<String> {
    s.log().iter().filter_map(|r| r.authorization().map(str::to_string)).collect()
}

fn count_target(s: &RecordingServer, marker: &str) -> usize {
    s.log().iter().filter(|r| r.body.contains(marker)).count()
}

/// Reads part of T-ISO-01 (04-17): connect, discover, search, recall and a fan-out over a+b put
/// only each brain's own bearer on its own wire.
#[tokio::test(flavor = "multi_thread")]
async fn t_iso_01_reads() {
    let w = World::new().await;
    let (app, a, b) = w.app().await;
    for id in [&a, &b] {
        app.connect(id).await.unwrap();
        app.capabilities(id).await.unwrap();
        for ev in [app.search(&[id], "q").await, app.recall(&[id], "q").await] {
            assert!(ev.iter().any(|e| e["kind"] == "batch"), "no rows: {ev:?}");
        }
    }
    let fan = app.search(&[&a, &b], "q-fan").await;
    app.recall(&[&a, &b], "q-fan").await;
    for id in [&a, &b] {
        let d = fan.iter().find(|e| e["kind"] == "brainDone" && e["brainId"] == id.as_str()).unwrap();
        assert_eq!(d["ok"], true, "{fan:?}");
    }

    assert!(!w.a.log().is_empty() && !w.b.log().is_empty());
    let (mut auth_a, mut auth_b) = (0, 0);
    for r in w.a.log() {
        if let Some(h) = r.authorization() {
            assert_eq!(h, format!("Bearer {}", w.tok_a));
            auth_a += 1;
        }
        assert!(!blob(&r).contains(&w.tok_b), "tokB_CANARY leaked to A");
    }
    for r in w.b.log() {
        if let Some(h) = r.authorization() {
            assert_eq!(h, format!("Bearer {}", w.tok_b));
            auth_b += 1;
        }
        assert!(!blob(&r).contains(&w.tok_a), "tokA leaked to B");
    }
    assert!(auth_a > 0 && auth_b > 0, "each brain must have been called with its own bearer");
    assert!(w.c.log().is_empty() && all_auth(&w.c).is_empty(), "C saw traffic or an Authorization header");
}

/// Full flow (page get, remember, queue replay): red until 04-22.
#[tokio::test(flavor = "multi_thread")]
async fn t_iso_01_token_wire_isolation() {
    let w = World::new().await;
    let (app, a, b) = w.app().await;
    for id in [&a, &b] {
        app.connect(id).await.unwrap();
        app.capabilities(id).await.unwrap();
        app.page_get(id, "people/x").await.unwrap();
        app.remember(id, "t-iso-01 note").await.unwrap();
        app.queue_flush(id).await.unwrap();
    }
    app.search(&[&a, &b], "q").await;
    app.recall(&[&a, &b], "q").await;

    assert!(!w.a.log().is_empty() && !w.b.log().is_empty());
    for r in w.a.log() {
        if let Some(h) = r.authorization() {
            assert_eq!(h, format!("Bearer {}", w.tok_a));
        }
        assert!(!blob(&r).contains(&w.tok_b), "tokB_CANARY leaked to A");
    }
    for r in w.b.log() {
        if let Some(h) = r.authorization() {
            assert_eq!(h, format!("Bearer {}", w.tok_b));
        }
        assert!(!blob(&r).contains(&w.tok_a), "tokA leaked to B");
    }
    assert!(all_auth(&w.c).is_empty(), "C received an Authorization header");
}

#[tokio::test(flavor = "multi_thread")]
async fn t_iso_02_endpoint_edit_purges_credential() {
    let w = World::new().await;
    let (app, a, b) = w.app().await;
    // Queued writes for a (stands in for `remember` while down; the queue is wired in 04-22).
    app.seed_outbox(&a, &w.a.url, 2);
    assert!(app.keychain_exists("brain", &a));
    app.update_endpoint(&a, &w.c.url).await;
    assert!(!app.keychain_exists("brain", &a), "origin change must delete brain:a");
    assert!(app.keychain_exists("brain", &b), "b credential must survive a's edit");
    let st = app.outbox_states(&a);
    assert_eq!(st.len(), 2);
    assert!(st.iter().all(|s| s == "held"), "queued items must be held: {st:?}");
}

/// Needs the live runtime from 04-12: the connect to the new origin must carry no credential.
#[tokio::test(flavor = "multi_thread")]
async fn t_iso_02_connect_sends_no_credential_to_new_origin() {
    let w = World::new().await;
    let (app, a, _b) = w.app().await;
    app.update_endpoint(&a, &w.c.url).await;
    w.c.clear_log();
    let _ = app.connect(&a).await;
    assert!(all_auth(&w.c).is_empty(), "connect to new origin carried a credential");
}

#[tokio::test(flavor = "multi_thread")]
async fn t_iso_03_redirect_not_followed() {
    let w = World::new().await;
    let (app, a, _b) = w.app().await;
    w.a.respond_307_to(&w.c.url);
    w.b.clear_log();
    w.c.clear_log();
    let _ = app.connect(&a).await;
    // A read attempt through the redirecting server must not follow the 307 either.
    let _ = app.search(&[&a], "redirect-q").await;
    assert!(!w.a.log().is_empty(), "the redirecting server must have been contacted");
    assert!(w.c.log().is_empty(), "307 was followed to C");
    assert!(w.b.log().is_empty(), "307 reached B");
}

#[tokio::test(flavor = "multi_thread")]
async fn t_iso_04_webview_surface_has_no_secrets() {
    let w = World::new().await;
    let (app, a, b) = w.app().await;
    let cmds = app.all_brain_commands();
    assert!(!cmds.is_empty());
    assert!(cmds.iter().all(|c| !c.to_lowercase().contains("token")), "token command name: {cmds:?}");
    w.a.set_down(true);
    let mut outputs: Vec<String> = vec![];
    for cmd in &cmds {
        for args in [
            json!({}),
            json!({"brainId": a}),
            json!({"brainId": b}),
            json!({"brainId": "nope"}),
            json!({"brainIds": [a, b], "query": "q"}),
        ] {
            let r = app.invoke_raw(cmd, args).await;
            outputs.push(match r {
                Ok(v) => v.to_string(),
                Err(e) => e,
            });
        }
    }
    for o in outputs {
        assert!(!o.contains(&w.tok_a) && !o.contains(&w.tok_b), "tokB_CANARY or tokA_CANARY in command output: {o}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn t_iso_05_logs_scrub_after_restart() {
    let w = World::new().await;
    let (app, a, b) = w.app().await;
    for id in [&a, &b] {
        let _ = app.connect(id).await;
    }
    w.b.set_down(true);
    // Read traffic (one brain up, one down) goes through the logged paths. (remember arrives in 04-21.)
    app.search(&[&a, &b], "log-q").await;
    // Fresh process: redact Registry is empty until connect re-registers the token.
    let app = app.restart().await;
    for id in [&a, &b] {
        let _ = app.connect(id).await;
    }
    let log = app.log_text().await;
    assert!(!log.is_empty(), "log capture must see output");
    assert!(!log.contains(&w.tok_a) && !log.contains(&w.tok_b), "tokB_CANARY or tokA_CANARY in log file");
}

#[tokio::test(flavor = "multi_thread")]
async fn t_iso_06_write_routing_under_switch() {
    let w = World::new().await;
    let (app, a, b) = w.app().await;
    app.set_ui_active(&b).await;
    app.remember(&a, "MARK-single").await.unwrap();
    assert_eq!(count_target(&w.a, "MARK-single"), 1);
    assert_eq!(count_target(&w.b, "MARK-single"), 0);

    let app = std::sync::Arc::new(app);
    let mut joins = vec![];
    for i in 0..50 {
        let app = app.clone();
        let (target, other) = if i % 2 == 0 { (a.clone(), b.clone()) } else { (b.clone(), a.clone()) };
        joins.push(tokio::spawn(async move {
            app.set_ui_active(&other).await; // UI churn must not affect routing
            app.remember(&target, &format!("MARK-{i:02}")).await.unwrap();
        }));
    }
    for j in joins {
        j.await.unwrap();
    }
    for i in 0..50 {
        let m = format!("MARK-{i:02}");
        let (own, other) = if i % 2 == 0 { (&w.a, &w.b) } else { (&w.b, &w.a) };
        assert_eq!(count_target(own, &m), 1, "{m} not delivered exactly once to its target");
        assert_eq!(count_target(other, &m), 0, "{m} reached the wrong brain");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn t_iso_07_no_write_fan_out() {
    let w = World::new().await;
    let (app, a, b) = w.app().await;
    for s in [&w.a, &w.b, &w.c] {
        s.clear_log();
    }
    let multi = format!("{a},{b}");
    for bad in ["*", "all", multi.as_str(), "", "no-such-brain"] {
        let r = app.remember(bad, "must-not-send").await;
        assert!(r.is_err(), "remember({bad:?}) was accepted");
    }
    for s in [&w.a, &w.b, &w.c] {
        assert!(s.log().is_empty(), "network traffic at {} for rejected write", s.name);
    }
}

/// Row ids of every item in the batch events of a stream, with the brain each row claims.
fn rows_of(events: &[serde_json::Value]) -> Vec<(String, String)> {
    events
        .iter()
        .filter(|e| e["kind"] == "batch")
        .flat_map(|e| e["items"].as_array().unwrap().clone())
        .map(|i| (i["brainId"].as_str().unwrap().to_string(), i["id"].as_str().unwrap().to_string()))
        .collect()
}

/// T-ISO-08 (04-17): every brain has its own cache database. The same query on a and b fills two
/// separate files; each holds only its own brain's rows; when b goes down it serves only its own
/// cache (or an offline error); a's database cannot be opened as brain b.
#[tokio::test(flavor = "multi_thread")]
async fn t_iso_08_cache_per_brain() {
    let w = World::new().await;
    let (app, a, b) = w.app().await;
    let first = app.search(&[&a, &b], "shared-query").await;
    let first_rows = rows_of(&first);
    assert!(first_rows.iter().any(|(_, id)| id.starts_with('A')) && first_rows.iter().any(|(_, id)| id.starts_with('B')));

    // two separate database files, each recording its own brain id
    let (pa, pb) = (app.db_path(&a), app.db_path(&b));
    assert!(pa.is_file() && pb.is_file() && pa != pb, "separate per-brain database files");
    assert_eq!(app.db_meta_brain_id(&a), a);
    assert_eq!(app.db_meta_brain_id(&b), b);

    // each brain's cache holds its own rows only (same query, same cache key, different files)
    let (ca, cb) = (app.cache_rows(&a), app.cache_rows(&b));
    // the capability snapshot ("caps") is not a read result; result rows are keyed by a query hash
    let search_rows = |rows: &[(String, String)]| -> Vec<(String, String)> { rows.iter().filter(|(k, _)| k != "caps").cloned().collect() };
    assert!(!search_rows(&ca).is_empty() && !search_rows(&cb).is_empty(), "both brains must have cached the query: {ca:?} {cb:?}");
    for (_, v) in &search_rows(&ca) {
        let items: Vec<serde_json::Value> = serde_json::from_str(v).unwrap_or_default();
        assert!(!items.is_empty());
        for i in items {
            assert_eq!(i["brainId"], a.as_str(), "foreign row in A's cache: {i}");
            assert!(i["id"].as_str().unwrap().starts_with('A'), "B-tagged row in A's cache: {i}");
        }
    }
    for (_, v) in &search_rows(&cb) {
        let items: Vec<serde_json::Value> = serde_json::from_str(v).unwrap_or_default();
        assert!(!items.is_empty());
        for i in items {
            assert_eq!(i["brainId"], b.as_str(), "foreign row in B's cache: {i}");
            assert!(i["id"].as_str().unwrap().starts_with('B'), "A-tagged row in B's cache: {i}");
        }
    }
    assert_ne!(search_rows(&ca), search_rows(&cb), "caches must differ, A and B return differently tagged rows");

    // B goes down: B answers from its own cache (stale) or reports offline; A's rows never appear
    w.b.set_down(true);
    let events = app.search(&[&b], "shared-query").await;
    let done = events.iter().find(|e| e["kind"] == "brainDone").expect("brainDone");
    assert_eq!(done["brainId"], b.as_str());
    if done["ok"] == true {
        assert_eq!(done["stale"], true, "{events:?}");
    } else {
        assert_eq!(done["error"], "[brain/offline]", "{events:?}");
    }
    for (brain, id) in rows_of(&events) {
        assert_eq!(brain, b, "row attributed to another brain under B: {events:?}");
        assert!(id.starts_with('B'), "A's row {id} appeared under B");
    }
    // a still answers from its own live server in the same breath
    let a_ev = app.search(&[&a, &b], "shared-query").await;
    for (brain, id) in rows_of(&a_ev) {
        let own = if id.starts_with('A') { &a } else { &b };
        assert_eq!(&brain, own, "row {id} carries the wrong brain: {a_ev:?}");
    }
    // B's down-time must not have written anything into A's cache or vice versa
    assert_eq!(search_rows(&app.cache_rows(&a)).len(), search_rows(&ca).len());

    // opening A's database as brain b (and the reverse) fails the meta.brain_id assertion
    for (db_of, as_brain) in [(&a, &b), (&b, &a)] {
        match app.open_cache_as(db_of, as_brain) {
            Err(brain_client::store::StoreError::WrongBrain) => {}
            Err(e) => panic!("expected WrongBrain, got {e:?}"),
            Ok(_) => panic!("cross-brain cache open succeeded"),
        }
    }
    // the same file opened as its own brain still works (the check is not simply always-failing)
    assert!(app.open_cache_as(&a, &a).is_ok());
}

/// Queued writes are delivered only to the brain whose queue they sit in; a crash during a send
/// leaves `uncertain`, and an uncertain item is re-sent only when its tool declares an idempotency key.
#[tokio::test(flavor = "multi_thread")]
async fn t_iso_09_queue_origin_binding_and_crash() {
    let w = World::new().await;
    let (app, a, b) = w.app().await;
    // Capabilities are known (and cached) before the servers go away.
    for id in [&a, &b] {
        app.connect(id).await.unwrap();
    }
    w.a.set_down(true);
    w.b.set_down(true);
    app.remember_queued(&a, "Q-A").await.unwrap();
    app.remember_queued(&b, "Q-B").await.unwrap();
    app.set_ui_active(&b).await;
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    for (id, other, mark) in [(&a, &w.b, "Q-A"), (&b, &w.a, "Q-B")] {
        let mut q = app.queue_list(id).await;
        for _ in 0..100 {
            // a send may be in flight at this very instant
            if q.iter().all(|i| i["state"] == "pending" && i["attempts"].as_i64().unwrap_or(0) >= 1) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            q = app.queue_list(id).await;
        }
        assert!(q.iter().all(|i| i["state"] == "pending"), "queued while down: {q:?}");
        assert!(q[0]["attempts"].as_i64().unwrap() >= 1, "replay was attempted with backoff: {q:?}");
        assert_eq!(count_target(other, mark), 0, "wrong server contacted");
    }
    // The servers return: each item is delivered once, to its origin server only.
    w.a.clear_log();
    w.b.clear_log();
    w.a.set_down(false);
    w.b.set_down(false);
    app.queue_flush(&a).await.unwrap();
    app.queue_flush(&b).await.unwrap();
    assert_eq!((count_target(&w.a, "Q-A"), count_target(&w.b, "Q-A")), (1, 0));
    assert_eq!((count_target(&w.b, "Q-B"), count_target(&w.a, "Q-B")), (1, 0));
    assert!(all_auth(&w.c).is_empty() && w.c.log().is_empty());

    // Crash mid-sending, keyed tool (gbrain `request_id`) against a server that deduplicates:
    // the item is re-sent with the SAME key and the server applies it once.
    w.a.dedup_by_request_id(true);
    app.remember(&a, "Q-CRASH").await.unwrap();
    app.kill_mid_sending(&a).await;
    // Crash mid-sending, tool without any idempotency key: never re-sent on its own.
    let d_server = RecordingServer::start_named("D", "generic-capabilities").await;
    let d = app.add_brain("d", &d_server.url, &["read", "write"], true).await;
    app.set_credential(&d, "tokD_unrelated").await;
    app.connect(&d).await.unwrap();
    app.slot_set(&d, "remember", Some("save_note"), true).await.unwrap();
    app.remember_nowait(&d, "Q-NOKEY").await.unwrap();
    for _ in 0..200 {
        if app.queue_list(&d).await[0]["state"] == "sent" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(app.queue_list(&d).await[0]["state"], "sent");
    app.kill_mid_sending(&d).await;

    let app = app.restart().await;
    let q = app.queue_list(&d).await;
    assert!(q.iter().any(|i| i["state"] == "uncertain"), "crashed item must be uncertain: {q:?}");
    let before = count_target(&d_server, "Q-NOKEY");
    let _ = app.connect(&d).await;
    let _ = app.queue_flush(&d).await;
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    assert_eq!(count_target(&d_server, "Q-NOKEY"), before, "auto-resent without a dedup key");
    assert_eq!(app.queue_list(&d).await[0]["state"], "uncertain");

    // The keyed item recovers by itself: same request id, deduplicated by the server.
    let _ = app.queue_flush(&a).await;
    for _ in 0..200 {
        if app.queue_list(&a).await.iter().all(|i| i["state"] == "sent") && w.a.dedup_hits() > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(app.queue_list(&a).await.iter().all(|i| i["state"] == "sent"), "{:?}", app.queue_list(&a).await);
    assert_eq!(w.a.dedup_hits(), 1, "exactly one deduplicated resend");
    assert_eq!(count_target(&w.a, "Q-CRASH"), 2, "original + one resend carrying the same key");
    assert_eq!(count_target(&w.b, "Q-CRASH"), 0);

    // Only the user's explicit Retry sends the keyless uncertain item.
    let qid = app.queue_list(&d).await[0]["id"].as_i64().unwrap();
    app.invoke_raw("brain_queue_retry", json!({"brainId": d, "queueId": qid})).await.unwrap();
    app.queue_flush(&d).await.unwrap();
    assert_eq!(count_target(&d_server, "Q-NOKEY"), before + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn t_iso_10_read_only_scope_blocks_writes() {
    let w = World::new().await;
    let app = IsoApp::new(&[&w.a, &w.b, &w.c]).await;
    let a = app.add_brain("a-ro", &w.a.url, &["read"], true).await;
    app.set_credential(&a, &w.tok_a).await;
    app.connect(&a).await.unwrap();
    w.a.clear_log();
    let r = app.remember(&a, "ro-write").await;
    assert!(r.is_err(), "read-only brain accepted a write");
    assert_eq!(count_target(&w.a, "ro-write"), 0);
    assert!(w.a.log().is_empty(), "network traffic for refused write");
    assert!(!app.search(&[&a], "q").await.is_empty(), "read must still work");
}

#[tokio::test(flavor = "multi_thread")]
async fn t_iso_11_remove_brain_cleans_up() {
    let w = World::new().await;
    let (app, a, b) = w.app().await;
    // Materialize both per-brain directories (the runtime does this on first use in 04-12).
    app.seed_outbox(&a, &w.a.url, 1);
    app.seed_outbox(&b, &w.b.url, 1);
    app.remove_brain(&a).await.unwrap();
    assert!(!app.keychain_exists("brain", &a));
    assert!(!app.data_dir().join("brains").join(&a).exists(), "brain dir not removed");
    assert!(app.keychain_exists("brain", &b), "b credential must survive");
    assert!(app.data_dir().join("brains").join(&b).exists());
    assert_eq!(app.outbox_states(&b), ["pending"], "b queue untouched");
}

/// Needs the live runtime from 04-12: b keeps working, the removed brain's runtime is gone.
#[tokio::test(flavor = "multi_thread")]
async fn t_iso_11_removed_runtime_gone() {
    let w = World::new().await;
    let (app, a, b) = w.app().await;
    app.connect(&a).await.unwrap();
    app.connect(&b).await.unwrap();
    app.remove_brain(&a).await.unwrap();
    w.b.clear_log();
    let ev = app.search(&[&b], "still-works").await;
    assert!(ev.iter().any(|e| e["kind"] == "batch"), "b search returned no rows: {ev:?}");
    assert!(!w.b.log().is_empty(), "b must keep working");
    let gone = app.search(&[&a], "removed").await;
    assert!(gone.iter().all(|e| e["kind"] == "refused"), "removed brain still searched: {gone:?}");
    assert!(app.connect(&a).await.is_err(), "removed runtime must be gone");
}

#[tokio::test(flavor = "multi_thread")]
async fn t_iso_12_stdio_env_isolation() {
    let Some(node) = IsoApp::node_path() else {
        panic!("T-ISO-12 needs node on PATH (the stdio fixture is a node script)");
    };
    std::env::set_var("LATTICE_ISO12_SENTINEL", "sentinel-iso12");
    let w = World::new().await;
    let app = IsoApp::new(&[&w.a, &w.b]).await;
    let fx = IsoApp::stdio_fixture();
    // Two stdio brains with DIFFERENT credential variables; both credentials sit in the keychain.
    let a = app.add_stdio_brain("sa", &node, &[&fx], "ISO_A_KEY").await;
    let b = app.add_stdio_brain("sb", &node, &[&fx], "ISO_B_KEY").await;
    app.set_credential(&a, &w.tok_a).await;
    app.set_credential(&b, &w.tok_b).await;
    for (id, own_var, own, other) in [(&a, "ISO_A_KEY", &w.tok_a, &w.tok_b), (&b, "ISO_B_KEY", &w.tok_b, &w.tok_a)] {
        let env: Vec<(String, String)> = app.stdio_child_env(id).await;
        let joined = env.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n");
        assert!(env.iter().any(|(k, v)| k == own_var && v == own), "own credential var missing: {env:?}");
        assert!(!joined.contains(other.as_str()), "other brain's credential in child env");
        assert!(!joined.contains("sentinel-iso12"), "app env sentinel leaked: {env:?}");
        assert!(
            !env.iter().any(|(k, _)| k == "HOME" || k.starts_with("LATTICE_") || k.starts_with("TAURI_")),
            "app env leaked to child: {env:?}"
        );
        let cred_vars = env.iter().filter(|(k, _)| k.to_lowercase().contains("auth") || k.to_lowercase().contains("key")).count();
        assert_eq!(cred_vars, 1, "exactly one credential variable expected: {env:?}");
    }
}

/// T-ISO-OAUTH (04-25): two OAuth brains against two authorization servers. Each server only ever
/// sees its own brain's issued access token, an origin edit purges the OAuth bundle and nothing is
/// sent to the new origin, and no command output contains an issued token.
#[tokio::test(flavor = "multi_thread")]
async fn t_iso_oauth() {
    let w = World::new().await;
    w.a.enable_oauth(3600);
    w.b.enable_oauth(3600);
    let app = IsoApp::new(&[&w.a, &w.b, &w.c]).await;
    let a = app.add_oauth_brain("oa", &w.a.url, true).await;
    let b = app.add_oauth_brain("ob", &w.b.url, true).await;
    app.oauth_sign_in(&a).await;
    app.oauth_sign_in(&b).await;
    for id in [&a, &b] {
        let h = app.connect(id).await.unwrap();
        assert_eq!(h["state"], "connected", "{h}");
    }
    app.search(&[&a, &b], "q").await;
    app.recall(&[&a, &b], "q").await;

    let (tok_a, tok_b) = (w.a.issued_access_tokens(), w.b.issued_access_tokens());
    assert!(!tok_a.is_empty() && !tok_b.is_empty());
    assert!(tok_a.iter().all(|t| t.starts_with("access_A_")) && tok_b.iter().all(|t| t.starts_with("access_B_")));
    for (own_server, own, other) in [(&w.a, &tok_a, &tok_b), (&w.b, &tok_b, &tok_a)] {
        let log = own_server.log();
        let authorized = log.iter().filter(|r| r.authorization().is_some()).count();
        assert!(authorized > 0, "no authorized request reached the server");
        for r in &log {
            if let Some(h) = r.authorization() {
                assert!(own.iter().any(|t| h == format!("Bearer {t}")), "foreign or unknown authorization on the wire");
            }
            let text = blob(r);
            assert!(other.iter().all(|t| !text.contains(t.as_str())), "the other brain's token reached this server");
        }
    }
    assert!(all_auth(&w.c).is_empty(), "C received an Authorization header");

    // Origin edit: the OAuth bundle is purged and the next connect sends nothing to C.
    assert!(app.keychain_exists("brain-oauth", &a) && app.keychain_exists("brain-oauth", &b));
    app.update_endpoint(&a, &w.c.url).await;
    assert!(!app.keychain_exists("brain-oauth", &a), "origin change must delete brain-oauth:a");
    assert!(app.keychain_exists("brain-oauth", &b), "b's bundle must survive a's edit");
    w.c.clear_log();
    let h = app.connect(&a).await.unwrap();
    assert_eq!(h["state"], "authRequired", "{h}");
    assert!(w.c.log().is_empty(), "connect after the edit sent something to C");
    assert!(all_auth(&w.c).is_empty());

    // Serialization sweep: no command ever returns an issued token.
    let mut outputs: Vec<String> = vec![];
    for cmd in &app.all_brain_commands() {
        for args in [
            json!({}),
            json!({"brainId": a}),
            json!({"brainId": b}),
            json!({"brainId": "nope"}),
            json!({"brainIds": [a, b], "query": "q"}),
        ] {
            outputs.push(match app.invoke_raw(cmd, args).await {
                Ok(v) => v.to_string(),
                Err(e) => e,
            });
        }
    }
    outputs.push(app.log_text().await);
    let all_tokens: Vec<String> =
        w.a.issued_access_tokens().into_iter().chain(w.b.issued_access_tokens()).collect();
    for o in &outputs {
        assert!(all_tokens.iter().all(|t| !o.contains(t.as_str())), "an issued OAuth token appeared in output: {o}");
    }
    for p in app.auth_payloads() {
        assert_eq!(p.as_object().unwrap().len(), 2, "brain:auth carries more than brainId and phase: {p}");
    }
}

// ---- brain_read / brain_public_info -----------------------------------------------------------

const READ_FX: &str = "readtools-capabilities";

struct ReadWorld {
    a: RecordingServer,
    b: RecordingServer,
    c: RecordingServer,
    tok_a: String,
    tok_b: String,
}

impl ReadWorld {
    async fn new() -> ReadWorld {
        let s = rand_suffix();
        ReadWorld {
            a: RecordingServer::start_named("A", READ_FX).await,
            b: RecordingServer::start_named("B", READ_FX).await,
            c: RecordingServer::start_named("C", READ_FX).await,
            tok_a: format!("tokA_CANARY_{s}"),
            tok_b: format!("tokB_CANARY_{s}"),
        }
    }

    async fn app(&self) -> (IsoApp, String, String) {
        let app = IsoApp::new(&[&self.a, &self.b, &self.c]).await;
        let a = app.add_brain("a", &self.a.url, &["read", "write"], true).await;
        let b = app.add_brain("b", &self.b.url, &["read", "write"], true).await;
        app.set_credential(&a, &self.tok_a).await;
        app.set_credential(&b, &self.tok_b).await;
        (app, a, b)
    }

    fn clear(&self) {
        for s in [&self.a, &self.b, &self.c] {
            s.clear_log();
        }
    }
}

async fn brain_read(app: &IsoApp, id: &str, tool: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
    app.invoke_raw("brain_read", json!({"brainId": id, "tool": tool, "args": args})).await
}

/// brain_read against A reaches only A, with only A's bearer; B and C see nothing and no output
/// carries either credential.
#[tokio::test(flavor = "multi_thread")]
async fn t_iso_read_tool_targets_one_brain() {
    let w = ReadWorld::new().await;
    let (app, a, b) = w.app().await;
    app.connect(&a).await.unwrap();
    app.connect(&b).await.unwrap();
    w.clear();
    let r = brain_read(&app, &a, "whoami", json!({"marker": "RT-A"})).await.unwrap();
    assert_eq!(r["tool"], "whoami");
    assert_eq!(r["text"], "A: RT-A");
    assert_eq!((r["isError"].as_bool(), r["truncated"].as_bool(), r["stale"].as_bool()), (Some(false), Some(false), Some(false)));
    let out = r.to_string();
    assert!(!out.contains(&w.tok_a) && !out.contains(&w.tok_b), "credential in brain_read output");

    assert_eq!(count_target(&w.a, "RT-A"), 1);
    assert!(w.b.log().is_empty() && w.c.log().is_empty(), "brain_read on A produced traffic elsewhere");
    let mut authed = 0;
    for r in w.a.log() {
        if let Some(h) = r.authorization() {
            assert_eq!(h, format!("Bearer {}", w.tok_a));
            authed += 1;
        }
        assert!(!blob(&r).contains(&w.tok_b), "tokB_CANARY leaked to A");
    }
    assert!(authed > 0);

    // and the reverse direction
    w.clear();
    let r = brain_read(&app, &b, "get_brain_identity", json!(null)).await.unwrap();
    assert_eq!(r["text"], "B: ");
    assert!(w.a.log().is_empty() && w.c.log().is_empty());
    assert!(w.b.log().iter().all(|r| !blob(r).contains(&w.tok_a)), "tokA leaked to B");
}

/// Refused reads (tool off the allowlist, bad arguments, brain without Read scope) never produce
/// network traffic, not even a connect.
#[tokio::test(flavor = "multi_thread")]
async fn t_iso_read_tool_refusals_are_offline() {
    let w = ReadWorld::new().await;
    let (app, a, _b) = w.app().await;
    let wo = app.add_brain("write-only", &w.c.url, &["write"], true).await;
    app.set_credential(&wo, "tokW_unrelated").await;
    w.clear();
    let big = json!({"k": "x".repeat(5000)});
    let deep = json!({"a": {"b": {"c": {"d": {}}}}});
    let cases: Vec<(&str, &str, serde_json::Value)> = vec![
        (a.as_str(), "put_page", json!({"slug": "x", "content": "y"})),
        (a.as_str(), "search", json!({"query": "q"})),
        (a.as_str(), "get_page", json!({})),
        (a.as_str(), "WHOAMI", json!({})),
        (a.as_str(), "whoami", big),
        (a.as_str(), "whoami", deep),
        (a.as_str(), "whoami", json!(["not", "an", "object"])),
        (a.as_str(), "whoami", json!({"q": "bad\u{0007}"})),
        (wo.as_str(), "whoami", json!({})),
        ("nope", "whoami", json!({})),
        ("*", "whoami", json!({})),
    ];
    for (id, tool, args) in cases {
        let e = brain_read(&app, id, tool, args.clone()).await.expect_err(&format!("{id} {tool} {args} was accepted"));
        assert!(e.starts_with("[brain/"), "{e}");
    }
    let e = brain_read(&app, &wo, "whoami", json!({})).await.unwrap_err();
    assert!(e.starts_with("[brain/scope]"), "{e}");
    for s in [&w.a, &w.b, &w.c] {
        assert!(s.log().is_empty(), "refused brain_read produced traffic at {}", s.name);
    }

    // allowlisted but not offered by this brain: refused after discovery, no tool call is sent
    let e = brain_read(&app, &a, "get_tags", json!({})).await.unwrap_err();
    assert!(e.starts_with("[brain/invalid]"), "{e}");
    assert!(!w.a.methods().iter().any(|m| m == "tools/call"), "tools/call sent for an unoffered tool");
    assert!(w.b.log().is_empty() && w.c.log().is_empty());
}

/// brain_public_info probes only this brain's origin and never sends a credential.
#[tokio::test(flavor = "multi_thread")]
async fn t_iso_public_info_sends_no_credential() {
    let w = ReadWorld::new().await;
    w.a.enable_oauth(3600);
    let (app, a, _b) = w.app().await;
    w.clear();
    let v = app.invoke_raw("brain_public_info", json!({"brainId": a})).await.unwrap();
    assert_eq!(v["endpoint"], w.a.url.as_str());
    assert_eq!(v["health"]["status"], "ok");
    assert_eq!(v["authServers"].as_array().unwrap().len(), 1);
    assert!(v["error"].is_null(), "{v}");
    let out = v.to_string();
    assert!(!out.contains(&w.tok_a) && !out.contains(&w.tok_b));

    let log = w.a.log();
    assert_eq!(log.len(), 2, "exactly the two public GETs: {:?}", log.iter().map(|r| r.path.clone()).collect::<Vec<_>>());
    for r in &log {
        assert_eq!(r.method, "GET");
        assert!(r.authorization().is_none(), "public probe carried an Authorization header");
        let text = blob(r);
        assert!(!text.contains(&w.tok_a) && !text.contains(&w.tok_b), "credential on a public probe");
    }
    assert!(w.b.log().is_empty() && w.c.log().is_empty());

    // a down server is reported in `error`, not as a failed command
    w.a.set_down(true);
    let v = app.invoke_raw("brain_public_info", json!({"brainId": a})).await.unwrap();
    assert!(v["health"].is_null());
    assert!(v["error"].as_str().unwrap().contains("health: HTTP 503"), "{v}");
    assert!(app.invoke_raw("brain_public_info", json!({"brainId": "nope"})).await.is_err());
}
