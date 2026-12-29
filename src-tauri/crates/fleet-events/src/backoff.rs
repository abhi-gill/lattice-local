//! Reconnect delays (LCC-25). What each way a session can end means for the next connection.
//!
//! - `pane-set-changed` and `max-duration` (a clean end, exit 0): reconnect at once, after one full read.
//! - Everything else is a failure and backs off: 5 s, doubling to 60 s. That covers exit **75** (`events-stream` refused because the
//!   fleet already has its two streams: `docs/tickets/LCC-18.md`, "back off like `error`"), 70 (the bridge could not start the
//!   helper), 124, a dead or killed ssh, and an `end` with `error`, `no-session`, `server-closed` or a reason this version does not
//!   know.
//! - 64, 65 and 69 are refusals of the request itself (a bad line, a verb the key does not allow, a fleet that is not in the group):
//!   retrying cannot help soon, so they wait the full 60 s.
//! - A session that stayed up for [`STABLE_MS`] resets the backoff, so one failure after a good run costs 5 s, not 60.
//! - A storm guard: two "immediate" reconnects within [`STORM_MS`] of each other (pane churn, a flapping subscription) fall back to
//!   the failure backoff instead of hammering the bridge.

pub const MIN_MS: u64 = 5_000;
pub const MAX_MS: u64 = 60_000;
pub const STABLE_MS: u64 = 60_000;
pub const STORM_MS: u64 = 2_000;
/// No line at all (not even a heartbeat, every 15 s) for this long: the stream is dead, kill it.
pub const DEAD_AFTER_MS: u64 = 45_000;

/// The exit codes of `events-stream` that the backoff cares about (bridge: `docs/design/ssh-bridge-user.md` section 2.1).
pub const EXIT_BAD_REQUEST: i32 = 64;
pub const EXIT_NOT_ALLOWED: i32 = 65;
pub const EXIT_UNKNOWN_FLEET: i32 = 69;
pub const EXIT_TOO_MANY_STREAMS: i32 = 75;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// The ssh process ended with this status.
    Code(i32),
    /// It could not be started, was killed, or ended on a signal.
    Failed,
}

#[derive(Debug, Clone)]
pub struct Backoff {
    next_ms: u64,
    last_immediate: Option<u64>,
}

impl Default for Backoff {
    fn default() -> Self {
        Self::new()
    }
}

impl Backoff {
    pub fn new() -> Self {
        Backoff {
            next_ms: MIN_MS,
            last_immediate: None,
        }
    }

    /// The delay for a failure; the next failure waits twice as long, up to [`MAX_MS`].
    pub fn fail(&mut self) -> u64 {
        let d = self.next_ms;
        self.next_ms = (d * 2).min(MAX_MS);
        d
    }

    pub fn reset(&mut self) {
        self.next_ms = MIN_MS;
    }

    /// A clean end: reconnect now, unless the previous clean end was less than [`STORM_MS`] ago.
    pub fn immediate(&mut self, now_ms: u64) -> u64 {
        let storm = self
            .last_immediate
            .is_some_and(|t| now_ms.saturating_sub(t) < STORM_MS);
        self.last_immediate = Some(now_ms);
        if storm {
            self.fail()
        } else {
            0
        }
    }

    /// The delay before the next connection after a session ended, and the new state of the backoff.
    /// `end` is the reason of the last `end` line, if one arrived; `stable` is whether the session had been up for
    /// [`STABLE_MS`].
    pub fn after_session(
        &mut self,
        exit: Exit,
        end: Option<&crate::line::EndReason>,
        stable: bool,
        now_ms: u64,
    ) -> u64 {
        use crate::line::EndReason::{MaxDuration, PaneSetChanged};
        if stable {
            self.reset();
        }
        match (exit, end) {
            (Exit::Code(0), Some(PaneSetChanged | MaxDuration)) => self.immediate(now_ms),
            (Exit::Code(EXIT_BAD_REQUEST | EXIT_NOT_ALLOWED | EXIT_UNKNOWN_FLEET), _) => {
                self.next_ms = MAX_MS;
                MAX_MS
            }
            _ => self.fail(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::line::EndReason;

    #[test]
    fn failures_double_from_five_to_sixty_seconds_and_stay_there() {
        let mut b = Backoff::new();
        let got: Vec<u64> = (0..7).map(|_| b.fail()).collect();
        assert_eq!(got, [5_000, 10_000, 20_000, 40_000, 60_000, 60_000, 60_000]);
        b.reset();
        assert_eq!(b.fail(), 5_000);
    }

    #[test]
    fn a_clean_end_reconnects_at_once() {
        let mut b = Backoff::new();
        for r in [EndReason::PaneSetChanged, EndReason::MaxDuration] {
            let mut b2 = b.clone();
            assert_eq!(
                b2.after_session(Exit::Code(0), Some(&r), false, 10_000),
                0,
                "{r:?}"
            );
        }
        assert_eq!(
            b.after_session(Exit::Code(0), Some(&EndReason::PaneSetChanged), false, 0),
            0
        );
    }

    #[test]
    fn exit_75_backs_off_like_an_error_and_keeps_growing() {
        let mut b = Backoff::new();
        let d: Vec<u64> = (0..4)
            .map(|i| b.after_session(Exit::Code(EXIT_TOO_MANY_STREAMS), None, false, i * 1000))
            .collect();
        assert_eq!(d, [5_000, 10_000, 20_000, 40_000]);
    }

    #[test]
    fn every_other_failure_backs_off() {
        for exit in [
            Exit::Code(70),
            Exit::Code(124),
            Exit::Code(255),
            Exit::Code(1),
            Exit::Failed,
        ] {
            let mut b = Backoff::new();
            assert_eq!(b.after_session(exit, None, false, 0), 5_000, "{exit:?}");
        }
        for r in [
            EndReason::Error,
            EndReason::NoSession,
            EndReason::ServerClosed,
            EndReason::Other("x".into()),
        ] {
            let mut b = Backoff::new();
            assert_eq!(
                b.after_session(Exit::Code(0), Some(&r), false, 0),
                5_000,
                "{r:?}"
            );
        }
        // exit 0 with no end line at all: the helper died quietly, so it is a failure too
        let mut b = Backoff::new();
        assert_eq!(b.after_session(Exit::Code(0), None, false, 0), 5_000);
    }

    #[test]
    fn a_refusal_of_the_request_waits_the_full_minute() {
        for code in [EXIT_BAD_REQUEST, EXIT_NOT_ALLOWED, EXIT_UNKNOWN_FLEET] {
            let mut b = Backoff::new();
            assert_eq!(
                b.after_session(Exit::Code(code), None, false, 0),
                60_000,
                "{code}"
            );
            assert_eq!(b.fail(), 60_000);
        }
    }

    #[test]
    fn a_stable_session_resets_the_backoff() {
        let mut b = Backoff::new();
        for _ in 0..4 {
            b.fail();
        }
        assert_eq!(b.after_session(Exit::Failed, None, true, 0), 5_000);
        assert_eq!(b.after_session(Exit::Failed, None, false, 0), 10_000); // and it grows again from there
    }

    #[test]
    fn two_clean_ends_close_together_are_a_storm() {
        let mut b = Backoff::new();
        let end = EndReason::PaneSetChanged;
        assert_eq!(
            b.after_session(Exit::Code(0), Some(&end), false, 100_000),
            0
        );
        assert_eq!(
            b.after_session(Exit::Code(0), Some(&end), false, 101_000),
            5_000,
            "1 s later"
        );
        assert_eq!(
            b.after_session(Exit::Code(0), Some(&end), false, 101_500),
            10_000,
            "still churning"
        );
        // calm again: 2 s since the last one
        assert_eq!(b.after_session(Exit::Code(0), Some(&end), true, 103_600), 0);
    }
}
