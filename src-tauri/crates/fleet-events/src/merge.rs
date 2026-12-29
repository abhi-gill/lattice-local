//! A poll that was in flight when a stream event arrived must not write the old status back (LCC-25 review, MUST 1).
//!
//! `read-all` is built on the VPS at about the moment the read starts and comes back a second or two later. A stream event that arrives in
//! that window (`blocked`, say) is applied at once; the reply, built before the event, then says `working`. Written over the cache, that
//! would send the alert tracker a false clear and the event log a reverse `agent.state` line, and because the agent stays blocked the stream
//! never sends another event: the wrong status would stand until the next safety read.
//!
//! The fix is made once, before the read reaches the event log, the cache and the tracker: the app notes when the read **started**
//! (a monotonic clock), keeps a [`StreamLedger`] of the last status each `(fleet, pane)` got from the stream and when, and before using the
//! read calls [`keep_stream_status`], which puts the stream's status over the read's for every pane the stream spoke about at or after
//! the read started. An event from before the read started is older than the read, so the read wins.

use std::collections::HashMap;

/// Entries older than this are dropped: no read lasts that long (the ssh call times out in seconds).
pub const LEDGER_KEEP_MS: u64 = 120_000;
/// A hard cap on the ledger, for a stream that spoke about a very large number of panes.
pub const LEDGER_MAX: usize = 4096;

/// The last stream status of each `(fleet, pane)` and when it arrived (milliseconds on the app's monotonic clock).
#[derive(Debug, Default)]
pub struct StreamLedger {
    seen: HashMap<(String, String), (String, u64)>,
}

impl StreamLedger {
    pub fn new() -> Self {
        Self::default()
    }

    /// A status change from the stream, at `at_ms`. Also drops what no read can still need.
    pub fn record(&mut self, fleet: &str, pane: &str, status: &str, at_ms: u64) {
        self.seen.insert(
            (fleet.to_string(), pane.to_string()),
            (status.to_string(), at_ms),
        );
        self.seen
            .retain(|_, (_, at)| at_ms.saturating_sub(*at) <= LEDGER_KEEP_MS);
        if self.seen.len() > LEDGER_MAX {
            // Keep the newest half: the ones a read in flight could depend on.
            let mut ats: Vec<u64> = self.seen.values().map(|(_, at)| *at).collect();
            ats.sort_unstable();
            let cut = ats[ats.len() / 2];
            self.seen.retain(|_, (_, at)| *at >= cut);
        }
    }

    /// The stream's status for the pane if the stream spoke at or after `since_ms`.
    pub fn newer_than(&self, fleet: &str, pane: &str, since_ms: u64) -> Option<&str> {
        self.seen
            .get(&(fleet.to_string(), pane.to_string()))
            .filter(|(_, at)| *at >= since_ms)
            .map(|(status, _)| status.as_str())
    }

    pub fn len(&self) -> usize {
        self.seen.len()
    }

    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }
}

/// Put the stream's status over the read's, for every agent of `fleet` (given as `(pane id, status)` pairs) whose pane the stream spoke
/// about at or after `read_started_ms`. Returns how many were kept. Call it on each fleet of a read before the read is used.
pub fn keep_stream_status<'a>(
    ledger: &StreamLedger,
    fleet: &str,
    read_started_ms: u64,
    agents: impl IntoIterator<Item = (&'a str, &'a mut String)>,
) -> usize {
    let mut kept = 0;
    for (pane, status) in agents {
        if let Some(streamed) = ledger.newer_than(fleet, pane, read_started_ms) {
            if status.as_str() != streamed {
                *status = streamed.to_string();
                kept += 1;
            }
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(p, s)| (p.to_string(), s.to_string()))
            .collect()
    }

    fn run(ledger: &StreamLedger, fleet: &str, since: u64, r: &mut [(String, String)]) -> usize {
        keep_stream_status(
            ledger,
            fleet,
            since,
            r.iter_mut().map(|(p, s)| (p.as_str(), s)),
        )
    }

    #[test]
    fn an_event_after_the_read_started_wins_over_the_read() {
        let mut l = StreamLedger::new();
        l.record("personal", "w1:p1", "blocked", 1_500);
        let mut r = rows(&[("w1:p1", "working"), ("w1:p2", "idle")]);
        assert_eq!(run(&l, "personal", 1_000, &mut r), 1);
        assert_eq!(r, rows(&[("w1:p1", "blocked"), ("w1:p2", "idle")]));
    }

    #[test]
    fn an_event_before_the_read_started_is_older_than_the_read_and_loses() {
        let mut l = StreamLedger::new();
        l.record("personal", "w1:p1", "blocked", 900);
        let mut r = rows(&[("w1:p1", "working")]);
        assert_eq!(run(&l, "personal", 1_000, &mut r), 0);
        assert_eq!(r, rows(&[("w1:p1", "working")]));
        // the boundary: an event at the very moment the read started counts as in the window
        l.record("personal", "w1:p1", "blocked", 1_000);
        assert_eq!(run(&l, "personal", 1_000, &mut r), 1);
    }

    #[test]
    fn only_the_same_fleet_and_pane_are_touched() {
        let mut l = StreamLedger::new();
        l.record("personal", "w1:p1", "blocked", 1_500);
        let mut other_fleet = rows(&[("w1:p1", "working")]);
        assert_eq!(run(&l, "other", 1_000, &mut other_fleet), 0);
        let mut other_pane = rows(&[("w1:p9", "working")]);
        assert_eq!(run(&l, "personal", 1_000, &mut other_pane), 0);
    }

    #[test]
    fn the_latest_event_for_a_pane_is_the_one_kept() {
        let mut l = StreamLedger::new();
        l.record("personal", "w1:p1", "blocked", 1_200);
        l.record("personal", "w1:p1", "working", 1_800);
        let mut r = rows(&[("w1:p1", "blocked")]);
        assert_eq!(run(&l, "personal", 1_000, &mut r), 1);
        assert_eq!(r, rows(&[("w1:p1", "working")]));
    }

    #[test]
    fn a_read_that_already_agrees_changes_nothing() {
        let mut l = StreamLedger::new();
        l.record("personal", "w1:p1", "blocked", 1_500);
        let mut r = rows(&[("w1:p1", "blocked")]);
        assert_eq!(run(&l, "personal", 1_000, &mut r), 0);
    }

    #[test]
    fn old_entries_are_dropped_and_the_ledger_is_capped() {
        let mut l = StreamLedger::new();
        l.record("personal", "w1:p1", "blocked", 1_000);
        l.record("personal", "w1:p2", "idle", 1_000 + LEDGER_KEEP_MS + 1);
        assert_eq!(
            l.newer_than("personal", "w1:p1", 0),
            None,
            "older than any read can be"
        );
        assert_eq!(l.len(), 1);
        let mut big = StreamLedger::new();
        for i in 0..(LEDGER_MAX as u64 + 500) {
            big.record("personal", &format!("w1:p{i}"), "idle", 10_000 + i);
        }
        assert!(big.len() <= LEDGER_MAX, "{}", big.len());
        assert!(
            big.newer_than("personal", &format!("w1:p{}", LEDGER_MAX as u64 + 499), 0)
                .is_some(),
            "the newest survive"
        );
    }
}
