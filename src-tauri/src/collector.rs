//! The Mac event collector (LCC-19; LCC-05 option (a), Decision on issue #6). Thin glue: the logic, the file format and
//! its tests live in `crates/event-log`. The fleet bridge's refresher (`commands::fleet::refresh_once`) feeds it every
//! read, the `events_week` command reads a week back, and `lib.rs` stops it cleanly on exit.
//!
//! Mac-only verification (this crate cannot build on the herd host): see docs/tickets/LCC-19.md.

use crate::commands::fleet::FleetSnapshot;
use event_log::{
    AgentObs, BrainObs, BridgeError, Collector, FleetObs, StreamOutcome, SystemClock, HEARTBEAT_S,
};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// Managed state: the collector of this run, or `None` when it could not start (another Lattice holds the lock, or the
/// directory cannot be written). Either way the bridge carries on; the coverage line then shows the week as a gap.
pub struct EventCollector {
    dir: PathBuf,
    inner: Mutex<Option<Collector<SystemClock>>>,
}

impl EventCollector {
    /// Start recording into `<data_dir>/events`.
    pub fn start(data_dir: &Path, app_version: &str) -> Self {
        let dir = data_dir.join("events");
        let inner = match Collector::start(&dir, app_version, HEARTBEAT_S, SystemClock) {
            Ok(c) => Some(c),
            Err(e) => {
                tracing::warn!("event log not recording: {e}");
                None
            }
        };
        Self {
            dir,
            inner: Mutex::new(inner),
        }
    }

    /// This run holds the event-log lock and is writing. False when another Lattice records, or the directory is unusable.
    pub fn recording(&self) -> bool {
        self.lock().is_some()
    }

    /// Where the weekly files are (never sent to the webview).
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn lock(&self) -> MutexGuard<'_, Option<Collector<SystemClock>>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A successful bridge read, after the MCP facts are merged in.
    pub fn snapshot(&self, fleets: &[FleetSnapshot]) {
        if let Some(c) = self.lock().as_mut() {
            c.observe_snapshot(&observations(fleets));
            c.tick();
        }
    }

    /// A failed bridge read: `ssh_started` is false when `ssh` itself could not run. The text is classified, never kept.
    pub fn read_failed(&self, ssh_started: bool, stderr: &str) {
        if let Some(c) = self.lock().as_mut() {
            c.observe_read_failed(BridgeError::classify(ssh_started, stderr));
            c.tick();
        }
    }

    /// A `pane.agent_status_changed` from the Herdr event stream (LCC-25 calls this). `None` when not recording.
    pub fn stream_status(
        &self,
        fleet: &str,
        pane_id: &str,
        agent_status: &str,
    ) -> Option<StreamOutcome> {
        self.lock()
            .as_mut()
            .map(|c| c.observe_pane_status(fleet, pane_id, agent_status))
    }

    /// Lattice is exiting: write `collector.stop` and release the lock.
    pub fn stop(&self) {
        if let Some(c) = self.lock().take() {
            c.stop(false);
        }
    }
}

/// The fields the collector may see. Titles, working directories and brain URLs are not passed on at all (design 6); pane
/// ids are, for the stream mapping, and the crate keeps them in memory only.
fn observations(fleets: &[FleetSnapshot]) -> Vec<FleetObs> {
    fleets
        .iter()
        .map(|f| FleetObs {
            name: f.name.clone(),
            service_active: f.service_active,
            brain: f.brain.as_ref().map(|b| BrainObs {
                name: b.name.clone(),
                reachable: b.reachable,
                mcp_connected: b.mcp_connected,
            }),
            agents: f
                .agents
                .iter()
                .map(|a| AgentObs {
                    name: a.name.clone(),
                    status: a.status.clone(),
                    pane_id: a.pane_id.clone(),
                })
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The second start on the same directory does not record (the first holds the lock), and says so through `recording()`,
    /// which `lib.rs` uses to decide whether to start the bridge's refresher at launch. Mac-only: this crate does not build
    /// on the herd host.
    #[test]
    fn only_the_run_that_holds_the_lock_is_recording() {
        let d = std::env::temp_dir().join(format!("lattice-collector-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let first = EventCollector::start(&d, "0.2.0");
        assert!(first.recording());
        let second = EventCollector::start(&d, "0.2.0");
        assert!(!second.recording());
        first.stop();
        assert!(!first.recording(), "a stopped run is no longer recording");
        let _ = std::fs::remove_dir_all(&d);
    }
}
