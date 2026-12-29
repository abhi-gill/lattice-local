//! The two ends of the stream contract against the same bytes: `helper-output.jsonl` is what the VPS helper prints for a real Herdr
//! capture (generated and checked by `scripts/vps/lattice-bridge/tests/test_capture.py`); here `fleet-events` parses it and the
//! driver plays it as a session.

use fleet_events::backoff::Exit;
use fleet_events::driver::{run, Applied, Io, Next, POLL_WAIT_MS};
use fleet_events::line::{parse_line, EndReason, Line, Status, StatusEvent};

const GOLDEN: &str = include_str!("fixtures/helper-output.jsonl");
const FLEET: &str = "personal";

#[test]
fn every_line_the_helper_prints_for_the_real_capture_parses() {
    let lines: Vec<Line> = GOLDEN
        .lines()
        .map(|l| {
            parse_line(l, FLEET)
                .expect("parses")
                .expect("is a known line")
        })
        .collect();
    assert_eq!(lines.len(), 4);
    assert!(
        matches!(&lines[0], Line::Hello { fleet, panes, .. } if fleet == FLEET && panes.len() == 6)
    );
    let statuses: Vec<(&str, Status)> = lines
        .iter()
        .filter_map(|l| match l {
            Line::Event(e) => Some((e.pane_id.as_str(), e.status)),
            _ => None,
        })
        .collect();
    assert_eq!(statuses, [("w5:p2", Status::Done), ("w5:p6", Status::Done)]);
    assert_eq!(lines[3], Line::End(EndReason::ServerClosed));
}

/// Plays the golden lines as one session, then stops.
struct Replay {
    lines: Vec<String>,
    spawned: bool,
    applied: Vec<StatusEvent>,
    reads: usize,
    up_log: Vec<bool>,
    now: u64,
}

impl Io for Replay {
    fn now_ms(&mut self) -> u64 {
        self.now
    }
    fn pause(&mut self, ms: u64) -> bool {
        self.now += ms;
        !self.spawned // after the one session, stop
    }
    fn full_read(&mut self) {
        self.reads += 1;
    }
    fn spawn(&mut self) -> Result<(), String> {
        self.spawned = true;
        Ok(())
    }
    fn next(&mut self, _wait: u64) -> Next {
        self.now += POLL_WAIT_MS;
        if self.lines.is_empty() {
            Next::Exited(Exit::Code(0))
        } else {
            Next::Line(self.lines.remove(0))
        }
    }
    fn kill(&mut self) {}
    fn apply(&mut self, e: &StatusEvent) -> Applied {
        self.applied.push(e.clone());
        Applied::Known
    }
    fn set_up(&mut self, up: bool) {
        if self.up_log.last() != Some(&up) {
            self.up_log.push(up);
        }
    }
    fn refresh_soon(&mut self) {}
}

#[test]
fn the_driver_plays_the_helpers_output_as_a_session() {
    let mut io = Replay {
        lines: GOLDEN.lines().map(str::to_string).collect(),
        spawned: false,
        applied: vec![],
        reads: 0,
        up_log: vec![],
        now: 0,
    };
    run(&mut io, FLEET);
    assert_eq!(io.reads, 1, "one full read before the subscription");
    assert_eq!(io.up_log, [false, true, false]);
    let got: Vec<(&str, &str)> = io
        .applied
        .iter()
        .map(|e| (e.pane_id.as_str(), e.status.as_str()))
        .collect();
    assert_eq!(got, [("w5:p2", "done"), ("w5:p6", "done")]);
}
