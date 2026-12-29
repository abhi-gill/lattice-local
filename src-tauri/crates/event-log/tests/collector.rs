//! The collector against a temp directory and a fake clock. The golden run (`fixtures/events/collector-run.jsonl`) is also
//! read by `tests/events/collector-run.test.ts` with LCC-06's `parseEventLog`, so the writer and the reader are checked
//! against each other. Regenerate it with `UPDATE_GOLDEN=1 cargo test -p event-log`.

use event_log::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

#[derive(Clone)]
struct Fake(Arc<AtomicU64>);
impl Clock for Fake {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}
impl Fake {
    fn at(ms: u64) -> Self {
        Self(Arc::new(AtomicU64::new(ms)))
    }
    fn set(&self, ms: u64) {
        self.0.store(ms, Ordering::SeqCst)
    }
    fn add(&self, ms: u64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

/// 2026-11-03T00:00:00.000Z, a Tuesday in 2026-W45 (the LCC-05 fixture's day).
const T0: u64 = 1_793_664_000_000;
const MIN: u64 = 60_000;

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("event-log-{tag}-{}-{}", std::process::id(), T0));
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

fn agent(name: &str, status: &str, pane: &str) -> AgentObs {
    AgentObs {
        name: name.into(),
        status: status.into(),
        pane_id: pane.into(),
    }
}

fn fleet(
    name: &str,
    active: bool,
    reachable: bool,
    mcp: Option<bool>,
    agents: Vec<AgentObs>,
) -> FleetObs {
    FleetObs {
        name: name.into(),
        service_active: active,
        brain: Some(BrainObs {
            name: format!("{name}-brain"),
            reachable,
            mcp_connected: mcp,
        }),
        agents,
    }
}

fn read(dir: &Path, week: &str) -> String {
    read_week(dir, week).unwrap().unwrap_or_default()
}

fn kinds(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| {
            let k = l.split("\"kind\":\"").nth(1).unwrap();
            k[..k.find('"').unwrap()].to_string()
        })
        .collect()
}

fn personal(status: &str) -> Vec<FleetObs> {
    vec![fleet(
        "personal",
        true,
        true,
        None,
        vec![
            agent("orchestrator", "idle", "w1:p1"),
            agent("lead-dev", status, "w1:p2"),
        ],
    )]
}

#[test]
fn start_baseline_then_only_changes() {
    let d = TempDir::new("baseline");
    let clock = Fake::at(T0);
    let mut c = Collector::start(&d.0, "0.2.0", HEARTBEAT_S, clock.clone()).unwrap();
    c.observe_snapshot(&personal("working"));
    let first = read(&d.0, "2026-W45");
    assert_eq!(
        kinds(&first),
        [
            "collector.start",
            "fleet.service",
            "brain.reachable",
            "agent.state",
            "agent.state"
        ]
    );
    assert_eq!(
        first
            .lines()
            .filter(|l| l.contains("\"base\":true"))
            .count(),
        4
    );
    assert!(first.contains(r#""agent":"lead-dev","from":null,"to":"working""#));

    clock.add(10_000);
    c.observe_snapshot(&personal("working"));
    assert_eq!(
        read(&d.0, "2026-W45"),
        first,
        "an unchanged snapshot writes nothing"
    );

    clock.add(10_000);
    c.observe_snapshot(&personal("blocked"));
    let last = read(&d.0, "2026-W45").lines().last().unwrap().to_string();
    assert!(
        last.contains(r#""kind":"agent.state""#)
            && last.contains(r#""from":"working","to":"blocked""#),
        "{last}"
    );
    assert!(!last.contains("\"base\""));
}

#[test]
fn a_second_collector_does_not_start() {
    let d = TempDir::new("lock");
    let _c = Collector::start(&d.0, "0.2.0", HEARTBEAT_S, Fake::at(T0)).unwrap();
    assert!(matches!(
        Collector::start(&d.0, "0.2.0", HEARTBEAT_S, Fake::at(T0)),
        Err(StartError::Busy)
    ));
}

#[test]
fn failed_reads_are_one_line_and_record_no_fleet_change() {
    let d = TempDir::new("fail");
    let clock = Fake::at(T0);
    let mut c = Collector::start(&d.0, "0.2.0", HEARTBEAT_S, clock.clone()).unwrap();
    c.observe_snapshot(&personal("working"));
    let n = read(&d.0, "2026-W45").lines().count();
    c.observe_read_failed(BridgeError::SshUnreachable);
    c.observe_read_failed(BridgeError::SshAuth); // still failing: no second line
    let text = read(&d.0, "2026-W45");
    assert_eq!(text.lines().count(), n + 1);
    assert!(text.lines().last().unwrap().contains(
        r#""kind":"bridge.read","src":"mac","fleet":null,"ok":false,"error":"ssh-unreachable""#
    ));
    // The pane stream is ignored while reads fail: the poll decides the state when it is back.
    assert_eq!(
        c.observe_pane_status("personal", "w1:p2", "blocked"),
        StreamOutcome::NotReady
    );
    c.observe_snapshot(&personal("working"));
    let text = read(&d.0, "2026-W45");
    assert_eq!(text.lines().count(), n + 2);
    assert!(text
        .lines()
        .last()
        .unwrap()
        .contains(r#""kind":"bridge.read","src":"mac","fleet":null,"ok":true"#));
}

#[test]
fn a_first_read_that_fails_is_recorded() {
    let d = TempDir::new("firstfail");
    let mut c = Collector::start(&d.0, "0.2.0", HEARTBEAT_S, Fake::at(T0)).unwrap();
    c.observe_read_failed(BridgeError::RemoteFailed);
    assert_eq!(
        kinds(&read(&d.0, "2026-W45")),
        ["collector.start", "bridge.read"]
    );
}

#[test]
fn the_stream_and_the_poll_record_a_change_once() {
    let d = TempDir::new("stream");
    let clock = Fake::at(T0);
    let mut c = Collector::start(&d.0, "0.2.0", HEARTBEAT_S, clock.clone()).unwrap();
    assert_eq!(
        c.observe_pane_status("personal", "w1:p2", "blocked"),
        StreamOutcome::NotReady
    );
    c.observe_snapshot(&personal("working"));
    let before = read(&d.0, "2026-W45").lines().count();
    clock.add(2_000);
    assert_eq!(
        c.observe_pane_status("personal", "w1:p2", "blocked"),
        StreamOutcome::Recorded
    );
    assert_eq!(
        c.observe_pane_status("personal", "w1:p2", "blocked"),
        StreamOutcome::Unchanged
    );
    clock.add(8_000);
    c.observe_snapshot(&personal("blocked")); // the poll now agrees: nothing more
    let text = read(&d.0, "2026-W45");
    assert_eq!(text.lines().count(), before + 1);
    assert!(text
        .lines()
        .last()
        .unwrap()
        .contains(r#""agent":"lead-dev","from":"working","to":"blocked""#));
    assert_eq!(
        c.observe_pane_status("personal", "w9:p9", "idle"),
        StreamOutcome::UnknownPane
    );
    assert_eq!(
        c.observe_pane_status("other", "w1:p2", "idle"),
        StreamOutcome::UnknownPane
    );
    assert_eq!(
        c.observe_pane_status("Bad Fleet", "w1:p2", "idle"),
        StreamOutcome::Invalid
    );
    assert_eq!(
        c.observe_pane_status("personal", "w1 p2", "idle"),
        StreamOutcome::Invalid
    );
}

#[test]
fn appear_leave_brain_and_mcp_changes() {
    let d = TempDir::new("changes");
    let clock = Fake::at(T0);
    let mut c = Collector::start(&d.0, "0.2.0", HEARTBEAT_S, clock.clone()).unwrap();
    c.observe_snapshot(&personal("working"));
    let mut next = personal("working");
    next[0].agents.remove(0); // orchestrator left
    next[0].agents.push(agent("junior-dev-1", "idle", "w1:p3"));
    next[0].brain.as_mut().unwrap().reachable = false;
    next[0].brain.as_mut().unwrap().mcp_connected = Some(true);
    next[0].service_active = false;
    clock.add(10_000);
    c.observe_snapshot(&next);
    let text = read(&d.0, "2026-W45");
    let tail: Vec<&str> = text.lines().skip(5).collect();
    assert_eq!(
        kinds(&tail.join("\n")),
        [
            "fleet.service",
            "brain.reachable",
            "brain.mcp",
            "agent.state",
            "agent.state"
        ]
    );
    assert!(tail
        .iter()
        .any(|l| l.contains(r#""agent":"junior-dev-1","from":null,"to":"idle""#)));
    assert!(tail
        .iter()
        .any(|l| l.contains(r#""agent":"orchestrator","from":"idle","to":null}"#)));
    assert!(tail.iter().any(|l| l.contains(r#""kind":"brain.mcp","src":"mac","fleet":"personal","brain":"personal-brain","connected":true"#)));
    // A fleet that leaves the read takes its agents with it. (A read naming no fleet at all is a failed read, see
    // `an_empty_read_is_a_failed_read_not_every_agent_leaving`.)
    let mut two = next.clone();
    two.push(fleet(
        "other",
        true,
        true,
        None,
        vec![agent("solo", "idle", "w2:p1")],
    ));
    clock.add(10_000);
    c.observe_snapshot(&two);
    clock.add(10_000);
    c.observe_snapshot(&next);
    let text = read(&d.0, "2026-W45");
    assert_eq!(
        text.lines().filter(|l| l.contains(r#""to":null"#)).count(),
        2,
        "orchestrator left earlier, solo left with its fleet: {text}"
    );
    assert!(text.contains(r#""agent":"solo","from":"idle","to":null"#));
}

#[test]
fn heartbeats_follow_the_period() {
    let d = TempDir::new("hb");
    let clock = Fake::at(T0);
    let mut c = Collector::start(&d.0, "0.2.0", 300, clock.clone()).unwrap();
    clock.add(299_000);
    c.tick();
    clock.add(1_000);
    c.tick();
    clock.add(10_000);
    c.tick();
    clock.add(290_000);
    c.tick();
    assert_eq!(
        kinds(&read(&d.0, "2026-W45")),
        [
            "collector.start",
            "collector.heartbeat",
            "collector.heartbeat"
        ]
    );
}

#[test]
fn a_new_week_starts_with_the_run_and_a_baseline() {
    let d = TempDir::new("rotate");
    let clock = Fake::at(T0);
    let mut c = Collector::start(&d.0, "0.2.0", 300, clock.clone()).unwrap();
    c.observe_snapshot(&personal("blocked"));
    clock.set(T0 + 6 * 86_400_000); // Monday 2026-11-09: 2026-W46
    c.tick();
    let w46 = read(&d.0, "2026-W46");
    assert_eq!(
        kinds(&w46),
        [
            "collector.start",
            "fleet.service",
            "brain.reachable",
            "agent.state",
            "agent.state",
            "collector.heartbeat"
        ]
    );
    let start = w46.lines().next().unwrap();
    assert!(
        start.contains("\"base\":true")
            && start.contains(&format!("\"collector\":\"{}\"", c.run_id())),
        "{start}"
    );
    assert!(w46.contains(r#""agent":"lead-dev","from":null,"to":"blocked""#));
    assert!(
        read(&d.0, "2026-W45").lines().count() == 5,
        "the old week is not touched"
    );
}

#[test]
fn a_full_file_is_capped_until_the_next_week() {
    let d = TempDir::new("cap");
    let path = d.0.join("events-2026-W45.jsonl");
    std::fs::write(
        &path,
        "x".repeat((FILE_CAP - LINE_CAP as u64 - 300) as usize),
    )
    .unwrap(); // up to the headroom the capped line needs
    let clock = Fake::at(T0);
    let mut c = Collector::start(&d.0, "0.2.0", 300, clock.clone()).unwrap(); // start fits
    c.observe_snapshot(&personal("working")); // the baseline does not: one capped line
    c.observe_snapshot(&personal("blocked"));
    let text = std::fs::read_to_string(&path).unwrap();
    let tail = &text[(FILE_CAP - LINE_CAP as u64 - 300) as usize..];
    assert_eq!(kinds(tail), ["collector.start", "collector.capped"]);
    assert!(c.stats().dropped_capped >= 2);
    clock.set(T0 + 6 * 86_400_000);
    c.observe_snapshot(&personal("idle"));
    assert!(
        read(&d.0, "2026-W46").contains(r#""from":"blocked","to":"idle""#),
        "recording resumes next week"
    );
}

#[test]
fn retention_keeps_sixty_weekly_files_and_nothing_else_is_touched() {
    let d = TempDir::new("retention");
    for i in 0..65u32 {
        let (y, w) = (2025 + i / 52, i % 52 + 1);
        std::fs::write(d.0.join(format!("events-{y}-W{w:02}.jsonl")), "").unwrap();
    }
    std::fs::write(d.0.join("notes.txt"), "keep").unwrap();
    std::fs::write(d.0.join("events-latest.jsonl"), "keep").unwrap();
    let _c = Collector::start(&d.0, "0.2.0", 300, Fake::at(T0)).unwrap();
    let weekly = std::fs::read_dir(&d.0)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("events-20"))
        .count();
    assert_eq!(weekly, 60);
    assert!(!d.0.join("events-2025-W01.jsonl").exists());
    assert!(d.0.join("notes.txt").exists() && d.0.join("events-latest.jsonl").exists());
}

#[test]
fn never_recorded_fields_never_appear() {
    let d = TempDir::new("never");
    let clock = Fake::at(T0);
    let mut c = Collector::start(&d.0, "0.2.0", 300, clock.clone()).unwrap();
    c.observe_snapshot(&personal("working"));
    c.observe_pane_status("personal", "w1:p2", "blocked");
    c.observe_read_failed(BridgeError::classify(
        true,
        "Permission denied (publickey) for root@example.test",
    ));
    let text = read(&d.0, "2026-W45");
    for never in [
        "\"title\"",
        "\"cwd\"",
        "\"pane_id\"",
        "w1:p",
        "\"url\"",
        "token",
        "example.test",
        "Permission",
    ] {
        assert!(!text.contains(never), "{never} in the log");
    }
    for line in text.lines() {
        assert!(line.len() < LINE_CAP);
        assert!(
            line.bytes().all(|b| (0x20..0x7f).contains(&b)),
            "ASCII only: {line}"
        );
    }
}

#[test]
fn invalid_names_are_skipped_never_guessed() {
    let d = TempDir::new("invalid");
    let mut c = Collector::start(&d.0, "0.2.0", 300, Fake::at(T0)).unwrap();
    let mut obs = personal("working");
    obs[0].agents.push(agent("Bad Name", "idle", "w1:p9"));
    obs.push(fleet("Evil\"fleet", true, true, None, vec![]));
    c.observe_snapshot(&obs);
    assert_eq!(c.stats().skipped_invalid, 2);
    let text = read(&d.0, "2026-W45");
    assert!(!text.contains("Bad") && !text.contains("Evil"));
    assert!(matches!(
        Collector::start(&d.0, "0.2 beta", 300, Fake::at(T0)),
        Err(StartError::BadAppVersion)
    ));
}

#[test]
fn read_week_names_only_weekly_files() {
    let d = TempDir::new("read");
    assert!(read_week(&d.0, "../secrets").is_err());
    assert!(read_week(&d.0, "2026-W45.jsonl").is_err());
    assert_eq!(read_week(&d.0, "2026-W45").unwrap(), None);
    std::fs::write(
        d.0.join("events-2026-W44.jsonl"),
        "x".repeat(FILE_CAP as usize + 1),
    )
    .unwrap();
    assert_eq!(
        read_week(&d.0, "2026-W44").unwrap(),
        None,
        "over the cap reads as absent"
    );
}

#[test]
fn stop_writes_quit_and_releases_the_lock() {
    let d = TempDir::new("stop");
    let c = Collector::start(&d.0, "0.2.0", 300, Fake::at(T0)).unwrap();
    c.stop(false);
    assert!(read(&d.0, "2026-W45")
        .lines()
        .last()
        .unwrap()
        .contains(r#""reason":"quit""#));
    let again = Collector::start(&d.0, "0.2.0", 300, Fake::at(T0 + MIN)).unwrap();
    again.stop(true);
    assert!(read(&d.0, "2026-W45")
        .lines()
        .last()
        .unwrap()
        .contains(r#""reason":"disabled""#));
}

/// A deterministic run that touches every kind this crate writes. The TS reader test parses it.
#[test]
fn golden_run() {
    let d = TempDir::new("golden");
    let clock = Fake::at(T0);
    let mut c = Collector::start(&d.0, "0.2.0", 21_600, clock.clone()).unwrap();
    let acme = |lead: &str, active: bool, reachable: bool, mcp: Option<bool>| {
        vec![
            fleet(
                "acme",
                active,
                reachable,
                mcp,
                vec![
                    agent("orchestrator", "idle", "w1:p1"),
                    agent("junior-dev-1", lead, "w1:p2"),
                ],
            ),
            fleet(
                "globex",
                true,
                true,
                Some(true),
                vec![agent("orchestrator", "idle", "w2:p1")],
            ),
        ]
    };
    c.observe_snapshot(&acme("working", true, true, None)); // baseline at 00:00
    clock.set(T0 + 130 * MIN); // 02:10, from the stream
    assert_eq!(
        c.observe_pane_status("acme", "w1:p2", "blocked"),
        StreamOutcome::Recorded
    );
    clock.set(T0 + 220 * MIN); // 03:40, from the poll
    c.observe_snapshot(&acme("working", true, true, Some(true)));
    clock.set(T0 + 360 * MIN); // 06:00
    c.tick();
    clock.set(T0 + 435 * MIN); // 07:15 to 07:45, a bridge outage
    c.observe_read_failed(BridgeError::SshUnreachable);
    clock.set(T0 + 465 * MIN);
    c.observe_snapshot(&acme("working", false, false, Some(false)));
    clock.set(T0 + 720 * MIN); // 12:00
    c.tick();
    clock.set(T0 + 780 * MIN); // 13:00, quit
    c.stop(false);
    let text = read(&d.0, "2026-W45");
    let golden =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/events/collector-run.jsonl");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &text).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(&golden).unwrap(),
        text,
        "UPDATE_GOLDEN=1 regenerates the golden file"
    );
}

// ---- LCC-19 second read: findings 2, 3 and 4 (each of these failed before the fix) ----

#[test]
fn a_capped_week_stays_readable_and_never_exceeds_the_read_cap() {
    // Finding 2: the `collector.capped` line used to be written past FILE_CAP, so read_week (and the TS reader) refused the
    // whole week, including the line that says why it stopped. Fill a week with the collector's own lines until it caps.
    for room in [900u64, 1000, 1100, 1200, 1300, 1400, 1500] {
        let d = TempDir::new(&format!("cap-read-{room}"));
        let path = d.0.join("events-2026-W45.jsonl");
        std::fs::write(&path, "x".repeat((FILE_CAP - room) as usize)).unwrap();
        let clock = Fake::at(T0);
        let mut c = Collector::start(&d.0, "0.2.0", 300, clock.clone()).unwrap();
        c.observe_snapshot(&personal("working"));
        for i in 0..40 {
            clock.add(10_000);
            c.observe_snapshot(&personal(if i % 2 == 0 { "blocked" } else { "working" }));
        }
        let len = std::fs::metadata(&path).unwrap().len();
        assert!(
            len <= FILE_CAP,
            "room {room}: the file is {} bytes over the cap",
            len as i64 - FILE_CAP as i64
        );
        let text = read_week(&d.0, "2026-W45")
            .unwrap()
            .unwrap_or_else(|| panic!("room {room}: a capped week must stay readable"));
        assert!(
            text.contains("\"kind\":\"collector.capped\""),
            "room {room}: the cap is recorded"
        );
    }
}

#[test]
fn a_rollover_caused_by_a_change_keeps_the_whole_baseline() {
    // Finding 3: the fleet being diffed was removed from the map before the diff, so a rollover triggered by its own first
    // change wrote a baseline without it (no service, no brain, no unchanged agent).
    let d = TempDir::new("roll-change");
    let clock = Fake::at(T0);
    let mut c = Collector::start(&d.0, "0.2.0", 300, clock.clone()).unwrap();
    c.observe_snapshot(&personal("idle"));
    clock.set(T0 + 6 * 86_400_000); // the first event of 2026-W46 is a change, not a heartbeat
    c.observe_snapshot(&personal("blocked"));
    let w46 = read(&d.0, "2026-W46");
    assert_eq!(
        kinds(&w46),
        [
            "collector.start",
            "fleet.service",
            "brain.reachable",
            "agent.state",
            "agent.state",
            "agent.state"
        ],
        "{w46}"
    );
    assert!(
        w46.contains(r#""base":true,"agent":"orchestrator","from":null,"to":"idle""#),
        "{w46}"
    );
    assert!(
        w46.contains(r#""base":true,"agent":"lead-dev","from":null,"to":"idle""#),
        "the baseline is the state before the change: {w46}"
    );
    assert!(
        w46.lines()
            .last()
            .unwrap()
            .contains(r#""agent":"lead-dev","from":"idle","to":"blocked""#),
        "{w46}"
    );
}

#[test]
fn a_rollover_caused_by_a_stream_event_writes_the_state_before_the_change() {
    // Finding 3, stream path: the new status was stored before the line was written, so the baseline already said `blocked`.
    let d = TempDir::new("roll-stream");
    let clock = Fake::at(T0);
    let mut c = Collector::start(&d.0, "0.2.0", 300, clock.clone()).unwrap();
    c.observe_snapshot(&personal("idle"));
    clock.set(T0 + 6 * 86_400_000);
    assert_eq!(
        c.observe_pane_status("personal", "w1:p2", "blocked"),
        StreamOutcome::Recorded
    );
    let w46 = read(&d.0, "2026-W46");
    assert!(
        w46.contains(r#""base":true,"agent":"lead-dev","from":null,"to":"idle""#),
        "{w46}"
    );
    assert!(
        w46.lines()
            .last()
            .unwrap()
            .contains(r#""agent":"lead-dev","from":"idle","to":"blocked""#),
        "{w46}"
    );
}

#[test]
fn an_empty_read_is_a_failed_read_not_every_agent_leaving() {
    // Finding 4: an exit-0 read with no fleet sections made every agent of every fleet "leave", then reappear.
    let d = TempDir::new("empty");
    let clock = Fake::at(T0);
    let mut c = Collector::start(&d.0, "0.2.0", 300, clock.clone()).unwrap();
    c.observe_snapshot(&personal("blocked"));
    let before = read(&d.0, "2026-W45").lines().count();
    clock.add(10_000);
    c.observe_snapshot(&[]);
    let text = read(&d.0, "2026-W45");
    assert_eq!(text.lines().count(), before + 1, "{text}");
    assert!(
        text.lines().last().unwrap().contains(
            r#""kind":"bridge.read","src":"mac","fleet":null,"ok":false,"error":"parse""#
        ),
        "{text}"
    );
    assert!(
        !text.contains(r#""to":null"#),
        "no agent is recorded as leaving: {text}"
    );
    clock.add(10_000);
    c.observe_snapshot(&personal("blocked")); // the next good read: recovered, and nothing else changed
    let text = read(&d.0, "2026-W45");
    assert_eq!(text.lines().count(), before + 2, "{text}");
    assert!(
        text.lines()
            .last()
            .unwrap()
            .contains(r#""kind":"bridge.read","src":"mac","fleet":null,"ok":true"#),
        "{text}"
    );
}

#[test]
fn a_first_empty_snapshot_is_still_a_baseline_of_nothing() {
    // An empty first read (no fleets known yet) is not a failure: there is nothing to lose.
    let d = TempDir::new("empty-first");
    let mut c = Collector::start(&d.0, "0.2.0", 300, Fake::at(T0)).unwrap();
    c.observe_snapshot(&[]);
    assert_eq!(kinds(&read(&d.0, "2026-W45")), ["collector.start"]);
}
