//! How often the full read (`read-all`, `FAST_EVERY` in `fleet.rs`) runs (LCC-25).
//!
//! While every stream is up the read is only a safety check, about once a minute. With no stream, or with any stream down, it
//! stays at 10 s: the poll is then the only source of truth, so it must not slow down.

use std::time::Duration;

pub const FAST_EVERY: Duration = Duration::from_secs(10);
pub const SAFETY_EVERY: Duration = Duration::from_secs(60);

/// `expected` streams should be running (one per fleet), `up` of them are. Slow down only when there is at least one
/// and all of them are up.
pub fn poll_every(expected: usize, up: usize) -> Duration {
    if expected > 0 && up >= expected {
        SAFETY_EVERY
    } else {
        FAST_EVERY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_poll_slows_down_only_while_every_stream_is_up() {
        assert_eq!(
            poll_every(0, 0),
            FAST_EVERY,
            "no streams: the poll is all there is"
        );
        assert_eq!(poll_every(1, 0), FAST_EVERY);
        assert_eq!(poll_every(2, 1), FAST_EVERY, "one stream down");
        assert_eq!(poll_every(1, 1), SAFETY_EVERY);
        assert_eq!(poll_every(3, 3), SAFETY_EVERY);
    }
}
