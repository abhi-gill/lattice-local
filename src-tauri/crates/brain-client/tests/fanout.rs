//! Plan 04-17: failure-isolated concurrent fan-out over the wire (BRAIN-04, BRAIN-05).
mod support;

use brain_client::auth::BrainAuth;
use brain_client::config::{AuthKind, BrainConfig, LocalScope, Transport};
use brain_client::fanout::{fan_out, fan_out_with, BrainReadCtx, CancelToken, EventSink};
use brain_client::netpolicy::{endpoint_fingerprint, validate_endpoint};
use brain_client::reads::ReadOutcome;
use brain_client::session::BrainSession;
use brain_client::store::BrainStore;
use brain_client::types::{BrainSearchEvent, Slot};
use brain_client::{BrainError, BrainId, ReadScope};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use support::recording_server::RecordingServer;

const FX: &str = "gbrain-capabilities";

fn cfg(id: &str, endpoint: &str) -> BrainConfig {
    BrainConfig {
        id: BrainId::parse(id).unwrap(),
        name: format!("name-{id}"),
        endpoint: endpoint.into(),
        transport: Transport::Http,
        auth: AuthKind::None,
        scopes: vec![LocalScope::Read],
        oauth_scopes: vec![],
        enabled: true,
        preset_id: Some("gbrain".into()),
        slot_overrides: BTreeMap::new(),
        lifecycle: None,
        allow_private_network: true,
        credential_origin: None,
        stdio: None,
    }
}

async fn ctx(id: &str, s: &RecordingServer, dir: &std::path::Path) -> BrainReadCtx {
    let cfg = cfg(id, &s.url);
    let session = BrainSession::connect(&cfg, BrainAuth::None).await.unwrap();
    let preset = brain_client::preset::find("gbrain");
    let profile = session.discover(&cfg, preset.as_ref()).await.unwrap();
    let fp = endpoint_fingerprint(&validate_endpoint(&cfg.endpoint, true).unwrap());
    let store = Arc::new(BrainStore::open(dir, &cfg.id, &fp).unwrap());
    BrainReadCtx { cfg, profile, session: Some(Arc::new(session)), store }
}

fn collector() -> (EventSink, Arc<Mutex<Vec<BrainSearchEvent>>>) {
    let log = Arc::new(Mutex::new(vec![]));
    let l = log.clone();
    (Arc::new(move |e| l.lock().unwrap().push(e)), log)
}

fn brain_of(e: &BrainSearchEvent) -> Option<&BrainId> {
    match e {
        BrainSearchEvent::Start { brain_id, .. }
        | BrainSearchEvent::Batch { brain_id, .. }
        | BrainSearchEvent::BrainDone { brain_id, .. } => Some(brain_id),
        BrainSearchEvent::Done { .. } => None,
    }
}

fn done_of<'a>(ev: &'a [BrainSearchEvent], id: &str) -> (bool, bool, Option<&'a str>) {
    ev.iter()
        .find_map(|e| match e {
            BrainSearchEvent::BrainDone { brain_id, ok, stale, error, .. } if brain_id.as_str() == id => {
                Some((*ok, *stale, error.as_deref()))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no brainDone for {id}: {ev:?}"))
}

fn count_done(ev: &[BrainSearchEvent]) -> usize {
    ev.iter().filter(|e| matches!(e, BrainSearchEvent::Done { .. })).count()
}

fn batches_of(ev: &[BrainSearchEvent], id: &str) -> Vec<brain_client::types::BrainItem> {
    ev.iter()
        .filter_map(|e| match e {
            BrainSearchEvent::Batch { brain_id, items, .. } if brain_id.as_str() == id => Some(items.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn all_succeed() {
    let (sa, sb) = (RecordingServer::start_named("A", FX).await, RecordingServer::start_named("B", FX).await);
    let dir = tempfile::tempdir().unwrap();
    let ctxs = vec![ctx("fa", &sa, dir.path()).await, ctx("fb", &sb, dir.path()).await];
    let (sink, log) = collector();
    fan_out(7, ctxs, Slot::Search, "needle".into(), 10, CancelToken::new(), Duration::from_secs(10), sink).await;
    let ev = log.lock().unwrap().clone();
    assert_eq!(count_done(&ev), 1);
    assert!(matches!(ev.last(), Some(BrainSearchEvent::Done { id }) if id == "7"));
    for (id, tag) in [("fa", 'A'), ("fb", 'B')] {
        assert_eq!(done_of(&ev, id), (true, false, None));
        let rows = batches_of(&ev, id);
        assert!(!rows.is_empty());
        for r in rows {
            assert_eq!(r.brain_id.as_str(), id);
            assert_eq!(r.brain_name, format!("name-{id}"));
            assert!(r.id.starts_with(tag), "row {} from the wrong brain", r.id);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn partial_failure_isolated() {
    let (sa, sb) = (RecordingServer::start_named("A", FX).await, RecordingServer::start_named("B", FX).await);
    let dir = tempfile::tempdir().unwrap();
    let ctxs = vec![ctx("fa", &sa, dir.path()).await, ctx("fb", &sb, dir.path()).await];
    sb.set_down(true);
    let (sink, log) = collector();
    fan_out(1, ctxs, Slot::Search, "q".into(), 10, CancelToken::new(), Duration::from_secs(10), sink).await;
    let ev = log.lock().unwrap().clone();
    assert_eq!(done_of(&ev, "fa"), (true, false, None));
    assert!(!batches_of(&ev, "fa").is_empty());
    let (ok, _, err) = done_of(&ev, "fb");
    assert!(!ok);
    assert_eq!(err, Some("[brain/offline]"));
    assert!(batches_of(&ev, "fb").is_empty());
    assert_eq!(count_done(&ev), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn per_brain_timeout() {
    let (sa, sb) = (RecordingServer::start_named("A", FX).await, RecordingServer::start_named("B", FX).await);
    let dir = tempfile::tempdir().unwrap();
    let ctxs = vec![ctx("fa", &sa, dir.path()).await, ctx("fb", &sb, dir.path()).await];
    sb.slow(5000);
    let (sink, log) = collector();
    let t = Instant::now();
    fan_out(1, ctxs, Slot::Search, "q".into(), 10, CancelToken::new(), Duration::from_millis(200), sink).await;
    assert!(t.elapsed() < Duration::from_secs(3), "slow brain held the search");
    let ev = log.lock().unwrap().clone();
    assert_eq!(done_of(&ev, "fa"), (true, false, None));
    assert_eq!(done_of(&ev, "fb"), (false, false, Some("[brain/timeout]")));
    assert_eq!(count_done(&ev), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_ends_with_single_done() {
    let (sa, sb) = (RecordingServer::start_named("A", FX).await, RecordingServer::start_named("B", FX).await);
    let dir = tempfile::tempdir().unwrap();
    let ctxs = vec![ctx("fa", &sa, dir.path()).await, ctx("fb", &sb, dir.path()).await];
    sa.slow(5000);
    sb.slow(5000);
    let (sink, log) = collector();
    let cancel = CancelToken::new();
    let c2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(150)).await;
        c2.cancel();
    });
    let t = Instant::now();
    fan_out(1, ctxs, Slot::Search, "q".into(), 10, cancel, Duration::from_secs(30), sink).await;
    assert!(t.elapsed() < Duration::from_secs(3), "cancel did not stop the work");
    let ev = log.lock().unwrap().clone();
    for id in ["fa", "fb"] {
        assert_eq!(done_of(&ev, id), (false, false, Some("[brain/cancelled]")));
    }
    assert_eq!(count_done(&ev), 1);
    assert!(matches!(ev.last(), Some(BrainSearchEvent::Done { .. })));
}

#[tokio::test(flavor = "multi_thread")]
async fn event_order_per_brain() {
    let (sa, sb) = (RecordingServer::start_named("A", FX).await, RecordingServer::start_named("B", FX).await);
    let dir = tempfile::tempdir().unwrap();
    let ctxs = vec![ctx("fa", &sa, dir.path()).await, ctx("fb", &sb, dir.path()).await];
    let (sink, log) = collector();
    fan_out(1, ctxs, Slot::Search, "q".into(), 10, CancelToken::new(), Duration::from_secs(10), sink).await;
    let ev = log.lock().unwrap().clone();
    for id in ["fa", "fb"] {
        let kinds: Vec<&str> = ev
            .iter()
            .filter(|e| brain_of(e).map(|b| b.as_str()) == Some(id))
            .map(|e| match e {
                BrainSearchEvent::Start { .. } => "start",
                BrainSearchEvent::Batch { .. } => "batch",
                BrainSearchEvent::BrainDone { .. } => "brainDone",
                BrainSearchEvent::Done { .. } => "done",
            })
            .collect();
        assert_eq!(kinds.first(), Some(&"start"), "{kinds:?}");
        assert_eq!(kinds.last(), Some(&"brainDone"), "{kinds:?}");
        assert!(kinds[1..kinds.len() - 1].iter().all(|k| *k == "batch"), "{kinds:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn duplicate_ids_collapsed() {
    let a = BrainId::parse("fa").unwrap();
    let scope = ReadScope::new(vec![a.clone(), a.clone()]).unwrap();
    assert_eq!(scope.ids().len(), 1);
    // Even if a caller bypasses ReadScope, the engine reads each brain once.
    let (sink, log) = collector();
    let calls = Arc::new(Mutex::new(0usize));
    let c = calls.clone();
    fan_out_with(
        1,
        vec![a.clone(), a.clone()],
        CancelToken::new(),
        Duration::from_secs(5),
        sink,
        move |_| {
            *c.lock().unwrap() += 1;
            Box::pin(async { Ok(ReadOutcome { items: vec![], stale: false, degraded: false }) })
        },
    )
    .await;
    assert_eq!(*calls.lock().unwrap(), 1);
    let ev = log.lock().unwrap().clone();
    assert_eq!(ev.iter().filter(|e| matches!(e, BrainSearchEvent::Start { .. })).count(), 1);
    assert_eq!(count_done(&ev), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn panic_in_one_brain_is_contained() {
    let (a, b) = (BrainId::parse("fa").unwrap(), BrainId::parse("fb").unwrap());
    let (sink, log) = collector();
    fan_out_with(1, vec![a, b], CancelToken::new(), Duration::from_secs(5), sink, |id| {
        Box::pin(async move {
            if id.as_str() == "fb" {
                panic!("boom");
            }
            Ok::<_, BrainError>(ReadOutcome { items: vec![], stale: false, degraded: false })
        })
    })
    .await;
    let ev = log.lock().unwrap().clone();
    assert_eq!(done_of(&ev, "fa"), (true, false, None));
    assert_eq!(done_of(&ev, "fb"), (false, false, Some("[brain/internal]")));
    assert_eq!(count_done(&ev), 1);
}
