//! A poll in flight when a stream event arrives must not write the old status back (LCC-25 review, MUST 1).
//!
//! The real alert tracker (`fleet-alerts`) and the real event-log collector (`event-log`) are driven the way the app drives them, with and without the
//! merge step: with it, an event between "read started" and "read returned" leaves `blocked` in the cache, writes no reverse `agent.state`
//! line and gives the tracker no clear; without it (the control run) all three go wrong, which shows the test would catch the bug.

use event_log::{AgentObs, Clock, Collector, FleetObs, StreamOutcome, HEARTBEAT_S};
use fleet_alerts::{Alert, AlertKind, AlertTracker, FleetReading, TrackerConfig};
use fleet_events::merge::{keep_stream_status, StreamLedger};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const FLEET: &str = "personal";
const PANE: &str = "w1:p1";
const AGENT: &str = "lead-dev";
/// 2026-11-03T00:00:00.000Z, a Tuesday in 2026-W45.
const T0: u64 = 1_793_664_000_000;

#[derive(Clone)]
struct Fake(Arc<AtomicU64>);
impl Clock for Fake {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("fleet-events-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn obs(status: &str) -> Vec<FleetObs> {
    vec![FleetObs {
        name: FLEET.into(),
        service_active: true,
        brain: None,
        agents: vec![AgentObs {
            name: AGENT.into(),
            status: status.into(),
            pane_id: PANE.into(),
        }],
    }]
}

fn reading(status: &str) -> Vec<FleetReading> {
    vec![FleetReading::from_parts(FLEET, true, [(AGENT, status)])]
}

struct Outcome {
    cached: String,
    state_lines: Vec<String>,
    alerts: Vec<Alert>,
}

/// One approval-free run of the race. `merge`: whether the read is passed through `keep_stream_status` before it is used.
fn race(merge: bool) -> Outcome {
    let dir = TempDir::new(if merge { "merge" } else { "control" });
    let wall = Fake(Arc::new(AtomicU64::new(T0)));
    let mut collector =
        Collector::start(&dir.0, "0.1.0", HEARTBEAT_S, wall.clone()).expect("collector starts");
    let mut tracker = AlertTracker::new(TrackerConfig {
        debounce_ms: 10_000,
        alert_existing: true,
    });
    let mut ledger = StreamLedger::new();
    let mut alerts = Vec::new();

    // t = 0: a first read; the agent is working.
    collector.observe_snapshot(&obs("working"));
    alerts.extend(tracker.tick(0, &reading("working")));

    // A poll starts at monotonic 1_000 ms. Its reply is built now and will say `working`.
    let read_started = 1_000;
    let stale_reply = "working";

    // At 1_500 ms the stream reports `blocked`: the app records it, tells the collector and ticks the tracker.
    wall.0.store(T0 + 1_500, Ordering::SeqCst);
    ledger.record(FLEET, PANE, "blocked", 1_500);
    assert_eq!(
        collector.observe_pane_status(FLEET, PANE, "blocked"),
        StreamOutcome::Recorded
    );
    let mut cache = "blocked".to_string(); // `apply` updates the cache
    alerts.extend(tracker.tick(1_500, &reading(&cache)));
    assert_eq!(
        alerts,
        vec![Alert {
            kind: AlertKind::Blocked,
            fleet: FLEET.into(),
            agent: AGENT.into()
        }],
        "the blocked alert goes at once"
    );

    // The reply returns at 2_500 ms, older than the event.
    wall.0.store(T0 + 2_500, Ordering::SeqCst);
    let mut reply = [(PANE.to_string(), stale_reply.to_string())];
    if merge {
        keep_stream_status(
            &ledger,
            FLEET,
            read_started,
            reply.iter_mut().map(|(p, s)| (p.as_str(), s)),
        );
    }
    cache = reply[0].1.clone(); // the cache write
    collector.observe_snapshot(&obs(&cache));
    alerts.extend(tracker.tick(2_500, &reading(&cache)));

    // No other event comes (the agent is still blocked) and the next read is a minute away; the tracker's debounce is 10 s.
    for t in [5_000, 8_000, 11_000, 14_000, 20_000] {
        wall.0.store(T0 + t, Ordering::SeqCst);
        alerts.extend(tracker.tick(t, &reading(&cache)));
    }
    collector.stop(false);
    let text = event_log::read_week(&dir.0, "2026-W45").unwrap().unwrap();
    let state_lines = text
        .lines()
        .filter(|l| l.contains("\"agent.state\""))
        .map(str::to_string)
        .collect();
    Outcome {
        cached: cache,
        state_lines,
        alerts,
    }
}

#[test]
fn an_event_between_read_start_and_read_return_survives_the_read() {
    let o = race(true);
    assert_eq!(o.cached, "blocked", "the cache keeps the stream's status");
    // the event log: the baseline `working` and the one real change, `working` -> `blocked`; nothing written back
    assert_eq!(o.state_lines.len(), 2, "{:#?}", o.state_lines);
    assert!(
        o.state_lines[0].contains("\"to\":\"working\""),
        "{}",
        o.state_lines[0]
    );
    assert!(
        o.state_lines[1].contains("\"from\":\"working\"")
            && o.state_lines[1].contains("\"to\":\"blocked\""),
        "{}",
        o.state_lines[1]
    );
    assert!(
        !o.state_lines
            .iter()
            .any(|l| l.contains("\"from\":\"blocked\"")),
        "no reverse line"
    );
    // the tracker: one blocked alert, and no clear, even long after the debounce
    assert_eq!(o.alerts.len(), 1, "{:?}", o.alerts);
    assert_eq!(o.alerts[0].kind, AlertKind::Blocked);
}

#[test]
fn control_without_the_merge_the_stale_reply_is_written_back() {
    let o = race(false);
    assert_eq!(o.cached, "working", "the old status stands in the cache");
    assert!(
        o.state_lines
            .iter()
            .any(|l| l.contains("\"from\":\"blocked\"") && l.contains("\"to\":\"working\"")),
        "a phantom reverse line: {:#?}",
        o.state_lines
    );
    assert!(
        o.alerts.iter().any(|a| a.kind == AlertKind::Cleared),
        "a false clear: {:?}",
        o.alerts
    );
}
