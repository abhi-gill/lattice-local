//! Plan 04-22: replay worker state machine (BRAIN-10): backoff, blocked_auth, uncertain, held.
mod support;

use brain_client::auth::BrainAuth;
use brain_client::config::{AuthKind, BrainConfig, LocalScope, Transport};
use brain_client::outbox::*;
use brain_client::preset;
use brain_client::session::BrainSession;
use brain_client::store::BrainStore;
use brain_client::types::{CapabilityProfile, QueueState, Slot};
use brain_client::{BrainId, WriteTarget};
use std::collections::BTreeMap;
use support::recording_server::RecordingServer;

const T0: i64 = 1_000_000;

fn fast() -> ReplayConfig {
    ReplayConfig { base_backoff_ms: 100, max_backoff_ms: 1_000, max_attempts: 8, jitter_pct: 0 }
}

fn cfg(endpoint: &str) -> BrainConfig {
    BrainConfig {
        id: BrainId::parse("t-replay").unwrap(),
        name: "t".into(),
        endpoint: endpoint.into(),
        transport: Transport::Http,
        auth: AuthKind::None,
        scopes: vec![LocalScope::Read, LocalScope::Write],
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

async fn rig(fixture: &str, use_preset: bool, override_remember: Option<&str>) -> Rig {
    let server = RecordingServer::start(fixture).await;
    let mut c = cfg(&server.url);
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

impl Rig {
    fn queue(&self, text: &str) -> i64 {
        let t = WriteTarget::new(self.cfg.id.clone());
        let p = prepare_remember(&self.cfg, &t, &self.profile, text, None).unwrap();
        enqueue(&self.store, &p, &fp(&self.server.url)).unwrap()
    }

    fn state(&self, id: i64) -> QueueState {
        get(&self.store, id).unwrap().unwrap().state
    }

    async fn pass(&self, now: i64) -> ReplayReport {
        let mut rng = || 0.5;
        run_once(&self.store, &self.session, &self.cfg, &fast(), &fp(&self.server.url), now, &mut rng).await.unwrap()
    }

    fn texts(&self) -> Vec<String> {
        self.server
            .calls()
            .into_iter()
            .filter(|(t, _)| t == "remember" || t == "save_note")
            .map(|(_, a)| a["text"].as_str().or(a["content"].as_str()).unwrap_or("").to_string())
            .collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn offline_then_online_delivers_in_order() {
    let r = rig("gbrain-capabilities", true, None).await;
    let ids = [r.queue("one"), r.queue("two"), r.queue("three")];
    r.server.set_down(true);
    let rep = r.pass(T0).await;
    assert!(rep.offline && rep.sent == 0, "{rep:?}");
    // The pass stopped at the first offline row: the later rows were not even tried.
    assert_eq!(r.state(ids[0]), QueueState::Pending);
    assert_eq!(get(&r.store, ids[1]).unwrap().unwrap().attempts, 0);
    // Still backing off: nothing is sent and the server is not contacted.
    r.server.clear_log();
    let rep = r.pass(T0 + 1).await;
    assert_eq!((rep.sent, rep.offline), (0, false));
    assert!(r.server.log().is_empty());
    r.server.set_down(false);
    let rep = r.pass(T0 + 10_000).await;
    assert_eq!(rep.sent, 3, "{rep:?}");
    assert_eq!(r.texts(), ["one", "two", "three"]);
    assert!(ids.iter().all(|i| r.state(*i) == QueueState::Sent));
}

#[test]
fn backoff_schedule_values() {
    let rc = fast();
    let s: Vec<i64> = (0..6).map(|n| backoff_ms(&rc, n, 0.5)).collect();
    assert_eq!(s, [100, 200, 400, 800, 1_000, 1_000]);
    let j = ReplayConfig { jitter_pct: 20, ..rc };
    assert_eq!(backoff_ms(&j, 1, 0.0), 160);
    assert_eq!(backoff_ms(&j, 1, 1.0), 240);
    // a huge attempt count cannot overflow
    assert_eq!(backoff_ms(&rc, 4_000_000, 0.5), 1_000);
}

#[tokio::test(flavor = "multi_thread")]
async fn backoff_grows_and_caps() {
    let r = rig("gbrain-capabilities", true, None).await;
    let id = r.queue("x");
    r.server.set_down(true);
    let mut now = T0;
    let mut gaps = vec![];
    for _ in 0..6 {
        let rep = r.pass(now).await;
        let next = rep.next_at_ms.expect("a retry time");
        gaps.push(next - now);
        now = next;
    }
    assert_eq!(gaps, [100, 200, 400, 800, 1_000, 1_000]);
    assert_eq!(r.state(id), QueueState::Pending);
}

#[tokio::test(flavor = "multi_thread")]
async fn blocked_auth_pauses_without_burning_attempts() {
    let r = rig("gbrain-capabilities", true, None).await;
    let (a, b) = (r.queue("one"), r.queue("two"));
    r.server.require_bearer("good-token");
    let rep = r.pass(T0).await;
    assert!(rep.blocked_auth && rep.sent == 0, "{rep:?}");
    for id in [a, b] {
        let it = get(&r.store, id).unwrap().unwrap();
        assert_eq!(it.state, QueueState::BlockedAuth);
        assert_eq!(it.attempts, 0, "a 401 must not burn attempts");
    }
    // blocked rows are skipped
    r.server.clear_log();
    let rep = r.pass(T0 + 60_000).await;
    assert_eq!((rep.sent, rep.blocked_auth), (0, false));
    assert!(r.server.log().is_empty());
    // credential re-entered
    assert_eq!(resume_blocked_auth(&r.store).unwrap(), 2);
    let good = BrainSession::connect(&r.cfg, BrainAuth::Bearer("good-token".to_string().into())).await.unwrap();
    let mut rng = || 0.5;
    let rep = run_once(&r.store, &good, &r.cfg, &fast(), &fp(&r.server.url), T0 + 61_000, &mut rng).await.unwrap();
    assert_eq!(rep.sent, 2, "{rep:?}");
    assert_eq!(r.state(a), QueueState::Sent);
}

#[tokio::test(flavor = "multi_thread")]
async fn crash_marks_uncertain() {
    let r = rig("gbrain-capabilities", true, None).await;
    let (a, b) = (r.queue("one"), r.queue("two"));
    mark_sending(&r.store, a).unwrap();
    assert_eq!(recover_after_crash(&r.store).unwrap(), 1);
    assert_eq!(r.state(a), QueueState::Uncertain);
    assert_eq!(r.state(b), QueueState::Pending);
    assert_eq!(recover_after_crash(&r.store).unwrap(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn uncertain_with_key_resends_once() {
    let r = rig("gbrain-capabilities", true, None).await;
    r.server.dedup_by_request_id(true);
    let id = r.queue("keyed");
    // First delivery reached the server; the process died before recording it.
    let mut rng = || 0.5;
    let st = send_one(&r.store, &r.session, &r.cfg, id, &fp(&r.server.url)).await.unwrap();
    assert_eq!(st, QueueState::Sent);
    r.store.with_conn(|c| c.execute("UPDATE outbox SET state='sending', sent_at=NULL", [])).unwrap();
    assert_eq!(recover_after_crash(&r.store).unwrap(), 1);
    assert_eq!(r.state(id), QueueState::Uncertain);

    let rep = run_once(&r.store, &r.session, &r.cfg, &fast(), &fp(&r.server.url), T0, &mut rng).await.unwrap();
    assert_eq!(rep.sent, 1, "{rep:?}");
    assert_eq!(r.server.dedup_hits(), 1, "the server deduplicated the resend");
    let calls = r.server.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].1["request_id"], calls[1].1["request_id"], "same client request id");
    // and never again
    let rep = run_once(&r.store, &r.session, &r.cfg, &fast(), &fp(&r.server.url), T0 + 1, &mut rng).await.unwrap();
    assert_eq!(rep.sent, 0);
    assert_eq!(r.server.calls().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn uncertain_without_key_never_auto_sent() {
    let r = rig("generic-capabilities", false, Some("save_note")).await;
    let id = r.queue("no-key");
    mark_sending(&r.store, id).unwrap();
    recover_after_crash(&r.store).unwrap();
    r.server.clear_log();
    for k in 0..3 {
        let rep = r.pass(T0 + k * 100_000).await;
        assert_eq!(rep.sent, 0);
    }
    assert!(r.server.calls().is_empty(), "zero requests for an uncertain item without a key");
    assert_eq!(r.state(id), QueueState::Uncertain);
    // The user decides: Retry sends it.
    retry(&r.store, id).unwrap();
    assert_eq!(r.pass(T0 + 500_000).await.sent, 1);
    assert_eq!(r.texts(), ["no-key"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn held_released_by_user_then_delivers() {
    let r = rig("gbrain-capabilities", true, None).await;
    let t = WriteTarget::new(r.cfg.id.clone());
    let p = prepare_remember(&r.cfg, &t, &r.profile, "held-note", None).unwrap();
    let id = enqueue(&r.store, &p, "old-fp").unwrap();
    r.server.clear_log();
    assert_eq!(r.pass(T0).await.held, 1);
    assert_eq!(r.state(id), QueueState::Held);
    assert_eq!(r.pass(T0 + 1_000).await.sent, 0);
    assert!(r.server.calls().is_empty(), "held rows are never sent automatically");
    release_held(&r.store, id, &fp(&r.server.url)).unwrap();
    assert_eq!(r.pass(T0 + 2_000).await.sent, 1);
    assert_eq!(r.texts(), ["held-note"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn max_attempts_fails() {
    let r = rig("gbrain-capabilities", true, None).await;
    let id = r.queue("x");
    r.server.set_down(true);
    let rc = ReplayConfig { max_attempts: 3, ..fast() };
    let mut rng = || 0.5;
    let mut now = T0;
    for _ in 0..4 {
        let rep = run_once(&r.store, &r.session, &r.cfg, &rc, &fp(&r.server.url), now, &mut rng).await.unwrap();
        now = rep.next_at_ms.unwrap_or(now + 100_000) + 1;
    }
    let it = get(&r.store, id).unwrap().unwrap();
    assert_eq!(it.state, QueueState::Failed);
    assert_eq!(it.last_error.as_deref(), Some("max_attempts"));
    assert_eq!(it.attempts, 3);
    // a failed item stays failed until the user retries it
    r.server.set_down(false);
    assert_eq!(r.pass(now + 100_000).await.sent, 0);
    retry(&r.store, id).unwrap();
    assert_eq!(r.pass(now + 200_000).await.sent, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn discard_refuses_sending() {
    let r = rig("gbrain-capabilities", true, None).await;
    let (a, b) = (r.queue("one"), r.queue("two"));
    mark_sending(&r.store, a).unwrap();
    assert!(discard(&r.store, a).is_err());
    assert_eq!(r.state(a), QueueState::Sending);
    discard(&r.store, b).unwrap();
    assert!(get(&r.store, b).unwrap().is_none());
    assert!(discard(&r.store, b).is_err(), "already gone");
    mark_sent(&r.store, a).unwrap();
    discard(&r.store, a).unwrap();
    assert!(list(&r.store).unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn next_wake_reports_idle_due_and_later() {
    let r = rig("gbrain-capabilities", true, None).await;
    assert_eq!(next_wake(&r.store, T0).unwrap(), Wake::Idle);
    let id = r.queue("x");
    assert_eq!(next_wake(&r.store, T0).unwrap(), Wake::Now);
    r.server.set_down(true);
    let rep = r.pass(T0).await;
    let at = rep.next_at_ms.unwrap();
    assert_eq!(next_wake(&r.store, T0).unwrap(), Wake::At(at));
    assert_eq!(next_wake(&r.store, at).unwrap(), Wake::Now);
    discard(&r.store, id).unwrap();
    assert_eq!(next_wake(&r.store, T0).unwrap(), Wake::Idle);
}
