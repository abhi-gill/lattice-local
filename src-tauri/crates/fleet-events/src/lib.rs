//! Real-time fleet events (LCC-25). Lattice keeps one SSH session per fleet to the restricted bridge's `events-stream`
//! verb (LCC-18, `docs/design/ssh-bridge-user.md` section 2.3, contract in `docs/tickets/LCC-18.md`) and feeds each
//! status change into the alert tracker, so a blocked alert leaves in under a second.
//!
//! This crate is the logic, with no process, SSH or Tauri code, so `cargo test` covers it on the herd:
//! - [`line`]: the JSON-line parser (`v`=1; `hello`, `event`, `heartbeat`, `end`).
//! - [`backoff`]: the reconnect delays, including exit 75 ("too many streams") and a storm guard.
//! - [`cadence`]: how often the full read runs while the streams are up (a safety check) and when they are not.
//! - [`merge`]: a poll in flight must not overwrite a newer stream status (the ledger and the merge step).
//! - [`driver`]: the session loop over a small [`driver::Io`] trait; the app implements it with `ssh` and threads,
//!   the tests with a fake clock and a scripted stream.

pub mod backoff;
pub mod cadence;
pub mod driver;
pub mod line;
pub mod merge;

pub use line::{EndReason, Line, LineError, Status, StatusEvent};
