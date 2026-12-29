//! The session loop for one fleet's stream (LCC-25), over a small [`Io`] trait.
//!
//! The app implements [`Io`] with `ssh -T <host> "events-stream <fleet>"`, a reader thread and the fleet cache; the tests implement it
//! with a fake clock and a scripted stream, so every transition below is tested on the herd without SSH.
//!
//! ```text
//!   ┌──────────────────────────────────────────────────────────────────────────────┐
//!   ▼                                                                              │
//!  pause(delay) → full_read → spawn → [hello: up] ... events ... → exit/end/dead ───┘  delay = Backoff::after_session
//! ```
//!
//! A full read always comes **before** the subscription (after a drop, and at the start), so the cache is current when events start
//! to change it; a second one is requested (non-blocking) after `hello`, to cover the moment between the read and the subscription.
//! The stream is "up" from `hello` until the session ends, which is what lets the app slow its poll (see [`crate::cadence`]).

use crate::backoff::{Backoff, Exit, DEAD_AFTER_MS, STABLE_MS};
use crate::line::{parse_line, Line, LineError, StatusEvent};

/// How long `Io::next` waits before it reports `Timeout` (the driver then checks for a dead stream).
pub const POLL_WAIT_MS: u64 = 1_000;

/// What happened on the session since the last call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// One line of stdout, without its newline.
    Line(String),
    /// The ssh process ended.
    Exited(Exit),
    /// Nothing within the wait.
    Timeout,
    /// The app is shutting down, or changed host or mode: end the loop.
    Stop,
}

/// Whether an event's pane is one the fleet cache knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    Known,
    /// A pane that is not in the cache (a new agent): the driver asks for a read.
    UnknownPane,
}

pub trait Io {
    fn now_ms(&mut self) -> u64;
    /// Wait `ms` before the next connection. `false` means stop.
    fn pause(&mut self, ms: u64) -> bool;
    /// One full read of the fleets (the app's `refresh_once`), blocking until it is done or given up.
    fn full_read(&mut self);
    /// Start the ssh session. `Err` is a failure to start (no ssh binary, no pipe).
    fn spawn(&mut self) -> Result<(), String>;
    fn next(&mut self, wait_ms: u64) -> Next;
    /// Kill the session (a dead stream, or a stop).
    fn kill(&mut self);
    /// Apply one status change to the cache and the alert tracker.
    fn apply(&mut self, event: &StatusEvent) -> Applied;
    /// The stream is up (`true`, from `hello`) or not.
    fn set_up(&mut self, up: bool);
    /// Ask for a full read without waiting for it.
    fn refresh_soon(&mut self);
    /// A line that did not parse. Default: ignore (the app may log a count, never the line).
    fn bad_line(&mut self, _why: LineError) {}
}

/// Run until [`Io::pause`] or [`Io::next`] says stop.
pub fn run(io: &mut dyn Io, fleet: &str) {
    let mut backoff = Backoff::new();
    let mut delay = 0;
    loop {
        io.set_up(false);
        if !io.pause(delay) {
            return;
        }
        io.full_read();
        if io.spawn().is_err() {
            delay = backoff.fail();
            continue;
        }
        let mut last_seen = io.now_ms();
        let mut up_since = None;
        let mut end = None;
        let exit = loop {
            match io.next(POLL_WAIT_MS) {
                Next::Stop => {
                    io.kill();
                    io.set_up(false);
                    return;
                }
                Next::Exited(x) => break x,
                Next::Timeout => {
                    if io.now_ms().saturating_sub(last_seen) >= DEAD_AFTER_MS {
                        io.kill();
                        break Exit::Failed;
                    }
                }
                Next::Line(l) => match parse_line(&l, fleet) {
                    Err(e) => io.bad_line(e),
                    Ok(None) => last_seen = io.now_ms(),
                    Ok(Some(line)) => {
                        last_seen = io.now_ms();
                        match line {
                            Line::Hello { .. } => {
                                up_since = Some(last_seen);
                                io.set_up(true);
                                io.refresh_soon();
                            }
                            Line::Event(ev) => {
                                if io.apply(&ev) == Applied::UnknownPane {
                                    io.refresh_soon();
                                }
                            }
                            Line::Heartbeat => {}
                            Line::End(r) => end = Some(r),
                        }
                    }
                },
            }
        };
        io.set_up(false);
        let now = io.now_ms();
        let stable = up_since.is_some_and(|t| now.saturating_sub(t) >= STABLE_MS);
        delay = backoff.after_session(exit, end.as_ref(), stable, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::line::Status;
    use std::collections::VecDeque;

    const FLEET: &str = "personal";

    fn hello() -> String {
        format!(r#"{{"v":1,"type":"hello","fleet":"{FLEET}","session":"S","panes":["w5:p1"]}}"#)
    }
    fn event(pane: &str, status: &str) -> String {
        format!(
            r#"{{"v":1,"type":"event","event":"pane.agent_status_changed","fleet":"{FLEET}","data":{{"pane_id":"{pane}","agent_status":"{status}"}}}}"#
        )
    }
    fn end(reason: &str) -> String {
        format!(r#"{{"v":1,"type":"end","reason":"{reason}"}}"#)
    }
    fn heartbeat() -> String {
        r#"{"v":1,"type":"heartbeat","ts":1}"#.to_string()
    }

    /// One scripted session: (milliseconds that pass before the item, the item).
    type Session = Vec<(u64, Next)>;

    struct Fake {
        now: u64,
        sessions: VecDeque<VecDeque<(u64, Next)>>,
        current: VecDeque<(u64, Next)>,
        log: Vec<String>,
        spawn_fails: usize,
        unknown_panes: Vec<String>,
        stop_at_pause: Option<usize>,
        pauses: usize,
    }

    impl Fake {
        fn new(sessions: Vec<Session>) -> Fake {
            Fake {
                now: 1_000_000,
                sessions: sessions.into_iter().map(VecDeque::from).collect(),
                current: VecDeque::new(),
                log: vec![],
                spawn_fails: 0,
                unknown_panes: vec![],
                stop_at_pause: None,
                pauses: 0,
            }
        }
        fn run(mut self) -> Vec<String> {
            run(&mut self, FLEET);
            self.log
        }
    }

    impl Io for Fake {
        fn now_ms(&mut self) -> u64 {
            self.now
        }
        fn pause(&mut self, ms: u64) -> bool {
            self.pauses += 1;
            if self.stop_at_pause == Some(self.pauses) {
                return false;
            }
            self.log.push(format!("pause {ms}"));
            self.now += ms;
            true
        }
        fn full_read(&mut self) {
            self.log.push("full_read".into());
        }
        fn spawn(&mut self) -> Result<(), String> {
            if self.spawn_fails > 0 {
                self.spawn_fails -= 1;
                self.log.push("spawn failed".into());
                return Err("no ssh".into());
            }
            self.log.push("spawn".into());
            self.current = self.sessions.pop_front().unwrap_or_default();
            Ok(())
        }
        fn next(&mut self, wait: u64) -> Next {
            match self.current.pop_front() {
                Some((dt, item)) => {
                    self.now += dt;
                    item
                }
                None if self.sessions.is_empty() => {
                    self.log.push("script over".into()); // the script is over: end the test
                    Next::Stop
                }
                None => {
                    self.now += wait;
                    Next::Timeout
                }
            }
        }
        fn kill(&mut self) {
            self.log.push("kill".into());
        }
        fn apply(&mut self, ev: &StatusEvent) -> Applied {
            self.log
                .push(format!("apply {} {}", ev.pane_id, ev.status.as_str()));
            if self.unknown_panes.contains(&ev.pane_id) {
                Applied::UnknownPane
            } else {
                Applied::Known
            }
        }
        fn set_up(&mut self, up: bool) {
            let line = format!("up {up}");
            if self.log.last() != Some(&line) {
                self.log.push(line);
            }
        }
        fn refresh_soon(&mut self) {
            self.log.push("refresh_soon".into());
        }
        fn bad_line(&mut self, why: LineError) {
            self.log.push(format!("bad {why:?}"));
        }
    }

    /// The log up to the end of the script: what the driver did on its own.
    fn before_the_end(log: &[String]) -> &[String] {
        let end = log
            .iter()
            .position(|l| l == "script over")
            .unwrap_or(log.len());
        &log[..end]
    }

    fn line(dt: u64, s: String) -> (u64, Next) {
        (dt, Next::Line(s))
    }
    fn exited(dt: u64, x: Exit) -> (u64, Next) {
        (dt, Next::Exited(x))
    }

    #[test]
    fn a_full_read_comes_before_every_subscription_and_events_apply_while_up() {
        let log = Fake::new(vec![
            vec![
                line(10, hello()),
                line(100, event("w5:p1", "blocked")),
                line(100, event("w5:p1", "working")),
                line(100, end("pane-set-changed")),
                exited(10, Exit::Code(0)),
            ],
            vec![line(10, hello())],
        ])
        .run();
        assert_eq!(
            log,
            [
                "up false",
                "pause 0",
                "full_read",
                "spawn",
                "up true",
                "refresh_soon",
                "apply w5:p1 blocked",
                "apply w5:p1 working",
                "up false", // the session ended: the poll goes back to 10 s
                "pause 0",
                "full_read",
                "spawn",
                "up true",
                "refresh_soon", // a clean end: at once, after one full read
                "script over",
                "kill",
                "up false",
            ]
        );
    }

    #[test]
    fn exit_75_backs_off_5_10_20_seconds_with_a_full_read_before_each_try() {
        let refused = || vec![exited(10, Exit::Code(75))];
        let log = Fake::new(vec![
            refused(),
            refused(),
            refused(),
            vec![line(10, hello())],
        ])
        .run();
        let waits: Vec<&String> = log.iter().filter(|l| l.starts_with("pause")).collect();
        assert_eq!(
            waits,
            ["pause 0", "pause 5000", "pause 10000", "pause 20000"]
        );
        // the order inside every attempt: pause, full read, spawn
        for w in log.windows(3).filter(|w| w[0].starts_with("pause")) {
            assert_eq!(
                (w[1].as_str(), w[2].as_str()),
                ("full_read", "spawn"),
                "{w:?}"
            );
        }
        assert!(
            !log.iter().any(|l| l == "up true")
                || log.iter().filter(|l| *l == "up true").count() == 1
        );
    }

    #[test]
    fn the_stream_counts_as_up_only_between_hello_and_the_end_of_the_session() {
        let log = Fake::new(vec![
            vec![
                line(10, event("w5:p1", "idle")), // before hello: applied, but not up
                line(10, hello()),
                exited(10, Exit::Code(255)),
            ],
            vec![],
        ])
        .run();
        let log = before_the_end(&log);
        let ups: Vec<&str> = log
            .iter()
            .filter(|l| l.starts_with("up"))
            .map(String::as_str)
            .collect();
        // down, up (hello), down when the session ends; the wait before reconnecting is "down" too, which is not logged twice
        assert_eq!(ups, ["up false", "up true", "up false"]);
        assert!(log.contains(&"apply w5:p1 idle".to_string()));
    }

    #[test]
    fn a_stream_with_no_line_for_45_seconds_is_killed_and_retried_after_5_seconds() {
        let log = Fake::new(vec![vec![line(10, hello())], vec![]]).run();
        // the first session says hello, then goes silent: Timeouts advance the fake clock 1 s each until 45 s
        assert!(log.iter().any(|l| l == "kill"), "{log:?}");
        let k = log.iter().position(|l| l == "kill").unwrap();
        assert_eq!(log[k + 1], "up false");
        assert_eq!(log[k + 2], "pause 5000");
    }

    #[test]
    fn heartbeats_keep_a_quiet_stream_alive() {
        let mut session = vec![line(10, hello())];
        for _ in 0..8 {
            session.push((14_000, Next::Line(heartbeat()))); // every 14 s for almost two minutes
        }
        session.push(exited(10, Exit::Code(0)));
        let log = Fake::new(vec![session, vec![]]).run();
        assert!(!before_the_end(&log).iter().any(|l| l == "kill"), "{log:?}");
    }

    #[test]
    fn garbage_does_not_keep_a_dead_stream_alive_but_an_unknown_type_does() {
        let mut garbage = vec![line(10, hello())];
        for _ in 0..50 {
            garbage.push((1_000, Next::Line("not json".into())));
        }
        garbage.push((1_000, Next::Timeout));
        let log = Fake::new(vec![garbage, vec![]]).run();
        assert!(
            before_the_end(&log).iter().any(|l| l == "kill"),
            "garbage must not count as liveness: {log:?}"
        );
        assert!(log.iter().any(|l| l == "bad NotJson"));

        let mut quiet_but_valid = vec![line(10, hello())];
        for _ in 0..50 {
            quiet_but_valid.push((1_000, Next::Line(r#"{"v":1,"type":"future"}"#.into())));
        }
        quiet_but_valid.push(exited(10, Exit::Code(0)));
        let log = Fake::new(vec![quiet_but_valid, vec![]]).run();
        assert!(!before_the_end(&log).iter().any(|l| l == "kill"));
    }

    #[test]
    fn lines_for_another_fleet_or_with_a_bad_version_are_not_applied() {
        let other = r#"{"v":1,"type":"event","event":"pane.agent_status_changed","fleet":"other","data":{"pane_id":"w9:p1","agent_status":"blocked"}}"#;
        let v2 = r#"{"v":2,"type":"heartbeat"}"#;
        let log = Fake::new(vec![vec![
            line(10, hello()),
            line(10, other.into()),
            line(10, v2.into()),
            exited(10, Exit::Code(0)),
        ]])
        .run();
        assert!(!log.iter().any(|l| l.starts_with("apply")), "{log:?}");
        assert_eq!(log.iter().filter(|l| l.starts_with("bad")).count(), 2);
    }

    #[test]
    fn an_event_for_a_pane_the_cache_does_not_know_asks_for_a_read() {
        let mut f = Fake::new(vec![vec![
            line(10, hello()),
            line(10, event("w5:p9", "working")),
            exited(10, Exit::Code(0)),
        ]]);
        f.unknown_panes.push("w5:p9".into());
        let log = f.run();
        let k = log.iter().position(|l| l == "apply w5:p9 working").unwrap();
        assert_eq!(log[k + 1], "refresh_soon");
    }

    #[test]
    fn a_session_that_stayed_up_resets_the_backoff() {
        // two quick failures (5 s, 10 s), then a long good session that ends in a failure: the wait is 5 s again, not 20 s
        let long = vec![
            line(10, hello()),
            (70_000, Next::Line(heartbeat())),
            exited(10, Exit::Failed),
        ];
        let log = Fake::new(vec![
            vec![exited(10, Exit::Failed)],
            vec![exited(10, Exit::Failed)],
            long,
            vec![],
        ])
        .run();
        let waits: Vec<&str> = log
            .iter()
            .filter(|l| l.starts_with("pause"))
            .map(String::as_str)
            .collect();
        assert_eq!(
            waits,
            ["pause 0", "pause 5000", "pause 10000", "pause 5000"]
        );
    }

    #[test]
    fn pane_churn_is_a_storm_and_backs_off() {
        let churn = || {
            vec![
                line(10, hello()),
                line(10, end("pane-set-changed")),
                exited(10, Exit::Code(0)),
            ]
        };
        let log = Fake::new(vec![churn(), churn(), churn(), vec![]]).run();
        let waits: Vec<&str> = log
            .iter()
            .filter(|l| l.starts_with("pause"))
            .map(String::as_str)
            .collect();
        // the first clean end reconnects at once; the second came within 2 s of it (a storm): 5 s; the third came after that pause, so
        // the churn has calmed down and it is at once again
        assert_eq!(waits, ["pause 0", "pause 0", "pause 5000", "pause 0"]);
    }

    #[test]
    fn churn_that_never_pauses_keeps_backing_off() {
        // ends separated by under 2 s each (no pause between them, as when a spawn fails fast): 0, then 5 s, 10 s, 20 s
        let mut b = crate::backoff::Backoff::new();
        let end = crate::line::EndReason::PaneSetChanged;
        let got: Vec<u64> = (0..4)
            .map(|i| b.after_session(Exit::Code(0), Some(&end), false, 1_000 + i * 500))
            .collect();
        assert_eq!(got, [0, 5_000, 10_000, 20_000]);
    }

    #[test]
    fn refusals_of_the_request_wait_a_minute() {
        let log = Fake::new(vec![vec![exited(10, Exit::Code(65))], vec![]]).run();
        assert!(log.contains(&"pause 60000".to_string()), "{log:?}");
    }

    #[test]
    fn a_failure_to_start_ssh_backs_off_and_retries() {
        let mut f = Fake::new(vec![vec![line(10, hello())]]);
        f.spawn_fails = 2;
        let log = f.run();
        let waits: Vec<&str> = log
            .iter()
            .filter(|l| l.starts_with("pause"))
            .map(String::as_str)
            .collect();
        assert_eq!(&waits[..3], ["pause 0", "pause 5000", "pause 10000"]);
        assert_eq!(log.iter().filter(|l| *l == "spawn failed").count(), 2);
    }

    #[test]
    fn stop_ends_the_loop_and_kills_the_session() {
        let mut f = Fake::new(vec![vec![line(10, hello()), (10, Next::Stop)]]);
        let mut sink = Vec::new();
        run(&mut f, FLEET);
        sink.extend(f.log.clone());
        assert_eq!(sink.last().unwrap(), "up false");
        assert!(sink.contains(&"kill".to_string()));
        // and a stop while waiting to reconnect never spawns again
        let mut g = Fake::new(vec![
            vec![exited(10, Exit::Failed)],
            vec![line(10, hello())],
        ]);
        g.stop_at_pause = Some(2);
        let log = g.run();
        assert_eq!(log.iter().filter(|l| *l == "spawn").count(), 1);
    }

    #[test]
    fn statuses_reach_the_cache_as_the_tracker_names_them() {
        assert_eq!(Status::Blocked.as_str(), "blocked");
    }
}
