//! The alert state machine. Fed one snapshot per tick, it returns the alerts to send.
//!
//! State is kept only for agents with an outstanding `Blocked` alert (one that has not been cleared):
//!
//! ```text
//!            blocked seen                       not blocked seen
//!   (none) ───────────────▶ Blocked ───────────────────────────▶ Clearing{since}
//!      ▲      emit Blocked     ▲                                    │   │
//!      │                       └──── blocked again (no alert) ──────┘   │ not blocked for ≥ debounce
//!      └───────────────────────────── emit Cleared ◀──────────────────┘
//! ```
//!
//! Rules (each has a test in `tests/tracker.rs`):
//! - Entering `blocked` alerts once at once; staying blocked alerts nothing.
//! - Leaving `blocked` alerts `Cleared` only after the agent has stayed out of `blocked` for the whole
//!   debounce window. A clear shorter than the window sends nothing at all, and the next `blocked` is
//!   not a new alert: that is the flap case.
//! - An agent missing from a readable roster is *not* cleared: it may have exited while blocked. Its
//!   state is kept for one window (so a roster hiccup does not re-alert) and then dropped silently.
//! - A fleet whose read failed, or that is absent from the tick, is frozen: nothing is cleared, nothing
//!   ages, and a clear window in progress restarts at the next observation: `Cleared` needs a full window of
//!   not-blocked time *observed* after the freeze. An agent whose status is `unknown` (or empty) is frozen the
//!   same way, and so is one that returns after leaving the roster.
//! - The first readable snapshot of each fleet: agents already blocked alert once by default
//!   (`alert_existing`), because the app may have been off when they blocked; switch it off to seed
//!   silently. Either way there is no storm on later ticks, and no second alert for the same block.

use std::collections::{BTreeMap, BTreeSet};

/// Default debounce window: 60 s.
pub const DEFAULT_DEBOUNCE_MS: u64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackerConfig {
    /// How long an agent must stay out of `blocked` before `Cleared` is sent.
    pub debounce_ms: u64,
    /// Alert for agents already blocked on a fleet's first readable snapshot.
    pub alert_existing: bool,
}

impl Default for TrackerConfig {
    fn default() -> Self {
        Self {
            debounce_ms: DEFAULT_DEBOUNCE_MS,
            alert_existing: true,
        }
    }
}

/// One agent as the bridge maps it from `FleetAgent`: name and status string only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentObservation {
    pub name: String,
    /// `idle | working | blocked | done | unknown` (compared trimmed and case-insensitively).
    pub status: String,
}

impl AgentObservation {
    pub fn new(name: &str, status: &str) -> Self {
        Self {
            name: name.to_string(),
            status: status.to_string(),
        }
    }
}

/// One fleet in a tick. `agents: None` means the read failed or the server is down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetReading {
    pub fleet: String,
    pub agents: Option<Vec<AgentObservation>>,
}

impl FleetReading {
    pub fn ok(fleet: &str, agents: Vec<AgentObservation>) -> Self {
        Self {
            fleet: fleet.to_string(),
            agents: Some(agents),
        }
    }

    /// The bridge's mapping of one fleet snapshot: `readable` is "the server answered and reported no error"; an
    /// unreadable fleet carries no agents (so a stale roster can never clear or raise anything).
    pub fn from_parts<'a>(
        fleet: &str,
        readable: bool,
        agents: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        if !readable {
            return Self::failed(fleet);
        }
        Self::ok(
            fleet,
            agents
                .into_iter()
                .map(|(n, s)| AgentObservation::new(n, s))
                .collect(),
        )
    }

    pub fn failed(fleet: &str) -> Self {
        Self {
            fleet: fleet.to_string(),
            agents: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertKind {
    Blocked,
    Cleared,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub kind: AlertKind,
    pub fleet: String,
    pub agent: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Obs {
    Unknown,
    NotBlocked,
    Blocked,
}

fn classify(status: &str) -> Obs {
    match status.trim().to_ascii_lowercase().as_str() {
        "blocked" => Obs::Blocked,
        "" | "unknown" => Obs::Unknown,
        _ => Obs::NotBlocked,
    }
}

#[derive(Debug, Clone, Copy)]
enum Phase {
    Blocked,
    Clearing { since: u64 },
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    phase: Phase,
    last_seen: u64,
    /// Not observed since `last_seen`: the fleet was unreadable, the status unknown, or the agent off the roster.
    /// A clear window in progress restarts at the next observation, so only observed not-blocked time counts.
    unobserved: bool,
}

impl Entry {
    /// The agent could not be observed this tick (fleet unreadable, status unknown): nothing ages, nothing clears.
    fn freeze(&mut self, now: u64) {
        self.unobserved = true;
        self.last_seen = now;
    }
}

pub struct AlertTracker {
    cfg: TrackerConfig,
    entries: BTreeMap<(String, String), Entry>,
    seeded: BTreeSet<String>,
}

impl AlertTracker {
    pub fn new(cfg: TrackerConfig) -> Self {
        Self {
            cfg,
            entries: BTreeMap::new(),
            seeded: BTreeSet::new(),
        }
    }

    /// Number of agents with an outstanding alert (for tests and diagnostics).
    pub fn outstanding(&self) -> usize {
        self.entries.len()
    }

    /// Feed one full snapshot taken at `now_ms` (any monotonic millisecond clock; injected so tests
    /// control time). Returns the alerts to send, in snapshot order.
    pub fn tick(&mut self, now_ms: u64, readings: &[FleetReading]) -> Vec<Alert> {
        let mut alerts = Vec::new();
        let readable: BTreeSet<&str> = readings
            .iter()
            .filter(|r| r.agents.is_some())
            .map(|r| r.fleet.as_str())
            .collect();

        // Fleets we could not read this tick stand still: nothing ages and a running clear window pauses.
        for ((fleet, _), e) in self.entries.iter_mut() {
            if !readable.contains(fleet.as_str()) {
                e.freeze(now_ms);
            }
        }

        for reading in readings {
            let Some(agents) = &reading.agents else {
                continue;
            };
            self.tick_fleet(now_ms, &reading.fleet, agents, &mut alerts);
        }
        alerts
    }

    fn tick_fleet(
        &mut self,
        now: u64,
        fleet: &str,
        agents: &[AgentObservation],
        alerts: &mut Vec<Alert>,
    ) {
        let first = self.seeded.insert(fleet.to_string());

        // One observation per name; duplicates resolve to the strongest (blocked > not blocked > unknown).
        let mut order: Vec<&str> = Vec::new();
        let mut seen: BTreeMap<&str, Obs> = BTreeMap::new();
        for a in agents {
            let obs = classify(&a.status);
            match seen.get_mut(a.name.as_str()) {
                Some(prev) => *prev = (*prev).max(obs),
                None => {
                    order.push(a.name.as_str());
                    seen.insert(a.name.as_str(), obs);
                }
            }
        }

        for name in order {
            let obs = seen[name];
            let key = (fleet.to_string(), name.to_string());
            let alert = |kind| Alert {
                kind,
                fleet: fleet.to_string(),
                agent: name.to_string(),
            };
            match (self.entries.get(&key).copied(), obs) {
                (None, Obs::Blocked) => {
                    self.entries.insert(
                        key,
                        Entry {
                            phase: Phase::Blocked,
                            last_seen: now,
                            unobserved: false,
                        },
                    );
                    if !first || self.cfg.alert_existing {
                        alerts.push(alert(AlertKind::Blocked));
                    }
                }
                (None, _) => {}
                (Some(mut e), obs) => {
                    if obs == Obs::Unknown {
                        e.freeze(now);
                        self.entries.insert(key, e);
                        continue;
                    }
                    // Observed again after a gap: a clear window in progress starts over.
                    if e.unobserved {
                        if let Phase::Clearing { since } = &mut e.phase {
                            *since = now;
                        }
                        e.unobserved = false;
                    }
                    e.last_seen = now;
                    match (e.phase, obs) {
                        (_, Obs::Unknown) => {}
                        (_, Obs::Blocked) => e.phase = Phase::Blocked,
                        (Phase::Blocked, Obs::NotBlocked) => {
                            e.phase = Phase::Clearing { since: now }
                        }
                        (Phase::Clearing { .. }, Obs::NotBlocked) => {}
                    }
                    if let (Phase::Clearing { since }, Obs::NotBlocked) = (e.phase, obs) {
                        if now.saturating_sub(since) >= self.cfg.debounce_ms {
                            self.entries.remove(&key);
                            alerts.push(alert(AlertKind::Cleared));
                            continue;
                        }
                    }
                    self.entries.insert(key, e);
                }
            }
        }

        // Agents that left a readable roster: no Cleared (we do not know they unblocked). Keep their state for
        // one window so a roster hiccup does not re-alert, then forget silently.
        let window = self.cfg.debounce_ms;
        self.entries.retain(|(f, a), e| {
            if f != fleet || seen.contains_key(a.as_str()) {
                return true;
            }
            e.unobserved = true;
            now.saturating_sub(e.last_seen) < window
        });
    }
}
