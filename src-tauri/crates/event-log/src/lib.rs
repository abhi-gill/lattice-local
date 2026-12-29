//! The Mac event collector (LCC-19): LCC-05 option (a), per the Decision on issue #6. Design: docs/design/event-history.md.
//!
//! Lattice feeds this crate what the fleet bridge already knows, and it appends the *changes* to an append-only JSONL log, one
//! file per ISO week in UTC (`events-2026-W45.jsonl`) under `<app_data_dir>/events/`. The reader and the weekly summary
//! (LCC-06, `src/agent/events/`) read those files; this crate writes exactly the v1 shape they accept.
//!
//! Two inputs, one state, so a change is recorded once whichever source sees it first:
//! - [`Collector::observe_snapshot`] / [`Collector::observe_read_failed`]: the bridge's 10 s poll (`refresh_once`).
//! - [`Collector::observe_pane_status`]: a real-time `pane.agent_status_changed` from the Herdr event stream (LCC-25, the
//!   `events-stream` bridge verb of LCC-18). The stream names a pane, not an agent, so it is mapped through the roster the
//!   last snapshot carried; the pane id itself is never written.
//!
//! Kinds written: `collector.start|heartbeat|stop|capped`, `bridge.read`, `fleet.service`, `agent.state`, `brain.reachable`,
//! `brain.mcp`. Ticket, release and deploy kinds wait on Abhi's open questions (issue #6) and are not written here.
//!
//! Never written (design section 6): pane text, explanations, agent titles, `cwd`, pane ids, brain URLs, error text, any
//! secret. Every value in a line is an enum or matches a fixed pattern ([`valid_name`]); a line is built from typed fields,
//! never copied from an input object, so there is nothing to escape.

mod time;

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub use time::{iso8601, iso_week, valid_week};

/// Bytes per line, newline included (design 3.2). A longer line is dropped, never written.
pub const LINE_CAP: usize = 1024;
/// Bytes per weekly file, and the read cap (design 5.4).
pub const FILE_CAP: u64 = 8 * 1024 * 1024;
/// Lines stop at `FILE_CAP - LINE_CAP`, so the one `collector.capped` line that explains the cap always fits and the file
/// never passes [`FILE_CAP`] (a file over it is refused whole by [`read_week`] and by the reader).
const APPEND_LIMIT: u64 = FILE_CAP - LINE_CAP as u64;
/// Weekly files kept; older ones are deleted when a run starts (design 5.5).
pub const RETENTION_FILES: usize = 60;
/// Heartbeat period of a real run (design 8.1).
pub const HEARTBEAT_S: u64 = 300;
const LOCK_FILE: &str = ".lock";

/// `[a-z0-9_-]{1,64}`, not starting with `-`: the bridge's `valid_name` (fleet, agent, brain names).
pub fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 64
        && !n.starts_with('-')
        && n.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
}

/// `[0-9A-Za-z.+-]{1,32}` (design 3.2, `app`).
pub fn valid_app_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 32
        && v.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".+-".contains(&c))
}

/// A pane id as Herdr gives it (`w5:p1`): kept in memory to map stream events, never written.
fn valid_pane(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 64
        && p.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b":_.-".contains(&c))
}

/// An agent's status: the bridge's (and Herdr's `AgentStatus`) five values. Anything else reads as `unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentStatus {
    Idle,
    Working,
    Blocked,
    Done,
    Unknown,
}

impl AgentStatus {
    pub fn parse(s: &str) -> Self {
        match s {
            "idle" => Self::Idle,
            "working" => Self::Working,
            "blocked" => Self::Blocked,
            "done" => Self::Done,
            _ => Self::Unknown,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Working => "working",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Unknown => "unknown",
        }
    }
}

/// Why a bridge read failed: an enum only, never the SSH error text (design 2 and 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeError {
    SshUnreachable,
    SshAuth,
    RemoteFailed,
    Parse,
}

impl BridgeError {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SshUnreachable => "ssh-unreachable",
            Self::SshAuth => "ssh-auth",
            Self::RemoteFailed => "remote-failed",
            Self::Parse => "parse",
        }
    }

    /// Classify a failed read from what the bridge has: whether `ssh` could be started at all, and its stderr. The text is
    /// only matched here, never kept.
    pub fn classify(ssh_started: bool, stderr: &str) -> Self {
        let e = stderr.to_ascii_lowercase();
        if !ssh_started
            || [
                "could not resolve",
                "connection refused",
                "connection timed out",
                "operation timed out",
                "no route to host",
                "network is unreachable",
                "connection closed",
                "connection reset",
            ]
            .iter()
            .any(|m| e.contains(m))
        {
            Self::SshUnreachable
        } else if [
            "permission denied",
            "publickey",
            "host key verification failed",
            "too many authentication failures",
        ]
        .iter()
        .any(|m| e.contains(m))
        {
            Self::SshAuth
        } else {
            Self::RemoteFailed
        }
    }
}

/// One agent as a snapshot shows it. `pane_id` is kept in memory for the stream mapping only.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentObs {
    pub name: String,
    pub status: String,
    pub pane_id: String,
}

/// A fleet's brain as a snapshot shows it. `mcp_connected` is `None` until the slow probe has run.
#[derive(Debug, Clone, PartialEq)]
pub struct BrainObs {
    pub name: String,
    pub reachable: bool,
    pub mcp_connected: Option<bool>,
}

/// One fleet as a successful bridge read shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct FleetObs {
    pub name: String,
    pub service_active: bool,
    pub brain: Option<BrainObs>,
    pub agents: Vec<AgentObs>,
}

/// Wall-clock time in epoch milliseconds. Tests use a fake.
pub trait Clock: Send {
    fn now_ms(&self) -> u64;
}

/// The system clock.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

/// Why a collector did not start.
#[derive(Debug)]
pub enum StartError {
    /// Another Lattice holds `events/.lock` (design 5.4): it collects, this one does not.
    Busy,
    BadAppVersion,
    Io(io::Error),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => f.write_str("another Lattice is already recording events"),
            Self::BadAppVersion => f.write_str("the app version is not a valid version string"),
            Self::Io(e) => write!(f, "the event log cannot be opened: {}", e.kind()),
        }
    }
}

impl From<io::Error> for StartError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// What happened to a stream event ([`Collector::observe_pane_status`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamOutcome {
    /// A change, written.
    Recorded,
    /// The agent already had that status (the poll saw it first, or a repeat).
    Unchanged,
    /// The pane is not in the last roster: the stream's own `pane-set-changed` end makes the client refresh.
    UnknownPane,
    /// No successful read yet, or the bridge is failing: the poll decides the state then.
    NotReady,
    /// A name or pane id that does not match its pattern.
    Invalid,
}

/// Counters for the status line and the tests. Nothing here is written to the log.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Stats {
    pub written: u64,
    /// Lines over [`LINE_CAP`].
    pub dropped_long: u64,
    /// Observations skipped while the week's file is capped.
    pub dropped_capped: u64,
    /// Fleets, agents or brains whose name fails [`valid_name`]: skipped, never guessed.
    pub skipped_invalid: u64,
    pub write_errors: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct BrainState {
    name: String,
    reachable: bool,
    mcp: Option<bool>,
}

#[derive(Debug, Clone, Default)]
struct FleetState {
    service: bool,
    brain: Option<BrainState>,
    agents: BTreeMap<String, AgentStatus>,
    /// pane id -> agent name, from the last snapshot (memory only).
    panes: HashMap<String, String>,
}

/// One v1 line, built field by field from validated values (design 3.1 key order: v, id, ts, kind, src, fleet, base, ...).
struct Line(String);

impl Line {
    fn new(id: &str, ts: &str, kind: &str, fleet: Option<&str>, base: bool) -> Self {
        let fleet = fleet.map_or_else(|| "null".to_string(), |f| format!("\"{f}\""));
        let mut s = format!("{{\"v\":1,\"id\":\"{id}\",\"ts\":\"{ts}\",\"kind\":\"{kind}\",\"src\":\"mac\",\"fleet\":{fleet}");
        if base {
            s.push_str(",\"base\":true");
        }
        Self(s)
    }
    fn s(mut self, k: &str, v: &str) -> Self {
        self.0.push_str(&format!(",\"{k}\":\"{v}\""));
        self
    }
    fn opt_status(mut self, k: &str, v: Option<AgentStatus>) -> Self {
        match v {
            Some(v) => self.0.push_str(&format!(",\"{k}\":\"{}\"", v.as_str())),
            None => self.0.push_str(&format!(",\"{k}\":null")),
        }
        self
    }
    fn b(mut self, k: &str, v: bool) -> Self {
        self.0.push_str(&format!(",\"{k}\":{v}"));
        self
    }
    fn n(mut self, k: &str, v: u64) -> Self {
        self.0.push_str(&format!(",\"{k}\":{v}"));
        self
    }
    fn end(mut self) -> String {
        self.0.push_str("}\n");
        self.0
    }
}

/// An event before it gets its id and timestamp.
enum Ev {
    Start {
        every: u64,
        base: bool,
    },
    Heartbeat,
    Stop {
        reason: &'static str,
    },
    Capped,
    BridgeRead {
        ok: bool,
        error: Option<BridgeError>,
    },
    Service {
        fleet: String,
        active: bool,
        base: bool,
    },
    Agent {
        fleet: String,
        agent: String,
        from: Option<AgentStatus>,
        to: Option<AgentStatus>,
        base: bool,
    },
    Reachable {
        fleet: String,
        brain: String,
        reachable: bool,
        base: bool,
    },
    Mcp {
        fleet: String,
        brain: String,
        connected: bool,
        base: bool,
    },
}

impl Ev {
    fn is_observation(&self) -> bool {
        !matches!(
            self,
            Ev::Start { .. } | Ev::Heartbeat | Ev::Stop { .. } | Ev::Capped
        )
    }
}

struct OpenFile {
    week: String,
    file: File,
    size: u64,
}

/// The collector of one Lattice run. All methods are cheap and never panic; a write error is counted, not raised, so the
/// bridge never stops because of the log.
pub struct Collector<C: Clock> {
    dir: PathBuf,
    clock: C,
    app: String,
    every_s: u64,
    run: String,
    seq: u64,
    _lock: File,
    file: Option<OpenFile>,
    capped_week: Option<String>,
    last_heartbeat_ms: u64,
    bridge_ok: Option<bool>,
    fleets: BTreeMap<String, FleetState>,
    baselined: bool,
    stats: Stats,
}

impl<C: Clock> Collector<C> {
    /// Start a run: take `dir/.lock`, delete weekly files beyond [`RETENTION_FILES`], write `collector.start`.
    pub fn start(dir: &Path, app: &str, every_s: u64, clock: C) -> Result<Self, StartError> {
        if !valid_app_version(app) {
            return Err(StartError::BadAppVersion);
        }
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(LOCK_FILE))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Err(StartError::Busy),
            Err(fs::TryLockError::Error(e)) => return Err(StartError::Io(e)),
        }
        let now = clock.now_ms();
        prune(dir, RETENTION_FILES, &iso_week(now));
        let mut c = Self {
            dir: dir.to_path_buf(),
            clock,
            app: app.to_string(),
            every_s: every_s.max(1),
            run: format!("m{now}"),
            seq: 0,
            _lock: lock,
            file: None,
            capped_week: None,
            last_heartbeat_ms: now,
            bridge_ok: None,
            fleets: BTreeMap::new(),
            baselined: false,
            stats: Stats::default(),
        };
        c.emit(Ev::Start {
            every: c.every_s,
            base: false,
        });
        Ok(c)
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// The run id (`m<epoch ms>`), as written in every collector line.
    pub fn run_id(&self) -> &str {
        &self.run
    }

    /// A successful bridge read. The first one of a run is written as the baseline (`base: true`, design 4.3); later ones
    /// write only what changed.
    pub fn observe_snapshot(&mut self, fleets: &[FleetObs]) {
        // A read that names no fleet at all, after fleets were known, is a read that failed to parse (a truncated or empty
        // answer), not every fleet being removed: recording it as the latter would make every agent "leave" and come back.
        if fleets.is_empty() && !self.fleets.is_empty() {
            self.observe_read_failed(BridgeError::Parse);
            return;
        }
        if self.bridge_ok == Some(false) {
            self.emit(Ev::BridgeRead {
                ok: true,
                error: None,
            });
        }
        self.bridge_ok = Some(true);
        let base = !self.baselined;
        let mut seen = Vec::new();
        for f in fleets {
            if !valid_name(&f.name) {
                self.stats.skipped_invalid += 1;
                continue;
            }
            seen.push(f.name.clone());
            // Cloned, not removed: if the first line of a new week is written while diffing this fleet, the baseline that
            // opens the file (built from `self.fleets`) must still hold this fleet as it was before the change.
            let prev = self.fleets.get(&f.name).cloned();
            let next = self.diff_fleet(f, prev.as_ref(), base);
            self.fleets.insert(f.name.clone(), next);
        }
        let gone: Vec<String> = self
            .fleets
            .keys()
            .filter(|k| !seen.contains(k))
            .cloned()
            .collect();
        for name in gone {
            // A fleet that left the read (removed from the bridge group): its agents leave the roster.
            if let Some(prev) = self.fleets.remove(&name) {
                for (agent, from) in prev.agents {
                    self.emit(Ev::Agent {
                        fleet: name.clone(),
                        agent,
                        from: Some(from),
                        to: None,
                        base: false,
                    });
                }
            }
        }
        self.baselined = true;
    }

    fn diff_fleet(&mut self, f: &FleetObs, prev: Option<&FleetState>, base: bool) -> FleetState {
        let mut next = FleetState {
            service: f.service_active,
            ..Default::default()
        };
        if prev.map(|p| p.service) != Some(f.service_active) {
            self.emit(Ev::Service {
                fleet: f.name.clone(),
                active: f.service_active,
                base,
            });
        }
        // Brain: a new or renamed brain is a fresh key (reachable, and mcp once known); otherwise only what changed.
        let prev_brain = prev.and_then(|p| p.brain.clone());
        match &f.brain {
            Some(b) if valid_name(&b.name) => {
                let same = prev_brain.as_ref().filter(|p| p.name == b.name);
                if same.map(|p| p.reachable) != Some(b.reachable) {
                    self.emit(Ev::Reachable {
                        fleet: f.name.clone(),
                        brain: b.name.clone(),
                        reachable: b.reachable,
                        base,
                    });
                }
                if let Some(conn) = b.mcp_connected {
                    if same.and_then(|p| p.mcp) != Some(conn) {
                        self.emit(Ev::Mcp {
                            fleet: f.name.clone(),
                            brain: b.name.clone(),
                            connected: conn,
                            base,
                        });
                    }
                }
                next.brain = Some(BrainState {
                    name: b.name.clone(),
                    reachable: b.reachable,
                    mcp: b.mcp_connected,
                });
            }
            Some(_) => {
                self.stats.skipped_invalid += 1;
                next.brain = prev_brain;
            }
            None => next.brain = prev_brain, // no kind for "no brain configured": keep the last known one
        }
        // Agents: appearances (from null), changes, and departures (to null).
        let prev_agents = prev.map(|p| p.agents.clone()).unwrap_or_default();
        for a in &f.agents {
            if !valid_name(&a.name) {
                self.stats.skipped_invalid += 1;
                continue;
            }
            let to = AgentStatus::parse(&a.status);
            let from = prev_agents.get(&a.name).copied();
            if from != Some(to) {
                self.emit(Ev::Agent {
                    fleet: f.name.clone(),
                    agent: a.name.clone(),
                    from,
                    to: Some(to),
                    base,
                });
            }
            next.agents.insert(a.name.clone(), to);
            if valid_pane(&a.pane_id) {
                next.panes.insert(a.pane_id.clone(), a.name.clone());
            }
        }
        for (agent, from) in prev_agents {
            if !next.agents.contains_key(&agent) {
                self.emit(Ev::Agent {
                    fleet: f.name.clone(),
                    agent,
                    from: Some(from),
                    to: None,
                    base: false,
                });
            }
        }
        next
    }

    /// A failed bridge read. Written once when reads start failing; no fleet or agent change is recorded until a read
    /// succeeds again (design 7.1: a failed read is not "fleet down").
    pub fn observe_read_failed(&mut self, error: BridgeError) {
        if self.bridge_ok != Some(false) {
            self.emit(Ev::BridgeRead {
                ok: false,
                error: Some(error),
            });
        }
        self.bridge_ok = Some(false);
    }

    /// A real-time status change from the Herdr event stream (LCC-25): `fleet` is the stream's fleet, `pane_id` and
    /// `agent_status` come from a `pane.agent_status_changed` event. Mapped to an agent through the last snapshot's roster.
    pub fn observe_pane_status(
        &mut self,
        fleet: &str,
        pane_id: &str,
        agent_status: &str,
    ) -> StreamOutcome {
        if !valid_name(fleet) || !valid_pane(pane_id) {
            return StreamOutcome::Invalid;
        }
        if self.bridge_ok != Some(true) || !self.baselined {
            return StreamOutcome::NotReady;
        }
        let to = AgentStatus::parse(agent_status);
        let Some(state) = self.fleets.get_mut(fleet) else {
            return StreamOutcome::UnknownPane;
        };
        let Some(agent) = state.panes.get(pane_id).cloned() else {
            return StreamOutcome::UnknownPane;
        };
        let from = state.agents.get(&agent).copied();
        if from == Some(to) {
            return StreamOutcome::Unchanged;
        }
        // The line first, the new state after: a week rollover caused by this very event opens the file with a baseline
        // of the state before it.
        self.emit(Ev::Agent {
            fleet: fleet.to_string(),
            agent: agent.clone(),
            from,
            to: Some(to),
            base: false,
        });
        if let Some(state) = self.fleets.get_mut(fleet) {
            state.agents.insert(agent, to);
        }
        StreamOutcome::Recorded
    }

    /// Call often (each bridge tick): writes `collector.heartbeat` once `every` seconds have passed.
    pub fn tick(&mut self) {
        let now = self.clock.now_ms();
        if now.saturating_sub(self.last_heartbeat_ms) >= self.every_s * 1000 {
            self.last_heartbeat_ms = now;
            self.emit(Ev::Heartbeat);
        }
    }

    /// A clean stop (`quit` when Lattice exits, `disabled` when recording is turned off). Releases the lock.
    pub fn stop(mut self, disabled: bool) {
        self.emit(Ev::Stop {
            reason: if disabled { "disabled" } else { "quit" },
        });
    }

    fn emit(&mut self, ev: Ev) {
        let now = self.clock.now_ms();
        let week = iso_week(now);
        if self.file.as_ref().map(|f| f.week.as_str()) != Some(week.as_str())
            && !self.open_week(&week, now)
        {
            return;
        }
        if (ev.is_observation() || matches!(ev, Ev::Heartbeat))
            && self.capped_week.as_deref() == Some(week.as_str())
        {
            self.stats.dropped_capped += 1;
            return;
        }
        let line = self.render(&ev, now);
        self.append(line, &week, now);
    }

    /// Open (or create) this week's file. A file opened mid-run starts with the run's `collector.start` and the known
    /// state as a baseline, so each file answers state questions on its own (design 4.3).
    fn open_week(&mut self, week: &str, now: u64) -> bool {
        let path = self.dir.join(format!("events-{week}.jsonl"));
        let file = match OpenOptions::new().create(true).append(true).open(&path) {
            Ok(f) => f,
            Err(_) => {
                self.stats.write_errors += 1;
                return false;
            }
        };
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        let mid_run = self.file.is_some();
        self.file = Some(OpenFile {
            week: week.to_string(),
            file,
            size,
        });
        if mid_run {
            let start = self.render(
                &Ev::Start {
                    every: self.every_s,
                    base: true,
                },
                now,
            );
            self.append(start, week, now);
            for ev in self.baseline() {
                let line = self.render(&ev, now);
                self.append(line, week, now);
            }
        }
        true
    }

    /// The known state as baseline events (`base: true`).
    fn baseline(&self) -> Vec<Ev> {
        let mut out = Vec::new();
        if !self.baselined {
            return out;
        }
        for (name, f) in &self.fleets {
            out.push(Ev::Service {
                fleet: name.clone(),
                active: f.service,
                base: true,
            });
            if let Some(b) = &f.brain {
                out.push(Ev::Reachable {
                    fleet: name.clone(),
                    brain: b.name.clone(),
                    reachable: b.reachable,
                    base: true,
                });
                if let Some(c) = b.mcp {
                    out.push(Ev::Mcp {
                        fleet: name.clone(),
                        brain: b.name.clone(),
                        connected: c,
                        base: true,
                    });
                }
            }
            for (agent, st) in &f.agents {
                out.push(Ev::Agent {
                    fleet: name.clone(),
                    agent: agent.clone(),
                    from: None,
                    to: Some(*st),
                    base: true,
                });
            }
        }
        out
    }

    fn render(&mut self, ev: &Ev, now: u64) -> String {
        let id = format!("{}-{}", self.run, self.seq);
        self.seq += 1;
        let ts = iso8601(now);
        match ev {
            Ev::Start { every, base } => Line::new(&id, &ts, "collector.start", None, *base)
                .s("collector", &self.run)
                .s("app", &self.app)
                .n("every", *every)
                .end(),
            Ev::Heartbeat => Line::new(&id, &ts, "collector.heartbeat", None, false)
                .s("collector", &self.run)
                .end(),
            Ev::Stop { reason } => Line::new(&id, &ts, "collector.stop", None, false)
                .s("collector", &self.run)
                .s("reason", reason)
                .end(),
            Ev::Capped => Line::new(&id, &ts, "collector.capped", None, false)
                .s("collector", &self.run)
                .end(),
            Ev::BridgeRead { ok, error } => {
                let l = Line::new(&id, &ts, "bridge.read", None, false).b("ok", *ok);
                match error {
                    Some(e) => l.s("error", e.as_str()).end(),
                    None => l.end(),
                }
            }
            Ev::Service {
                fleet,
                active,
                base,
            } => Line::new(&id, &ts, "fleet.service", Some(fleet), *base)
                .b("active", *active)
                .end(),
            Ev::Agent {
                fleet,
                agent,
                from,
                to,
                base,
            } => Line::new(&id, &ts, "agent.state", Some(fleet), *base)
                .s("agent", agent)
                .opt_status("from", *from)
                .opt_status("to", *to)
                .end(),
            Ev::Reachable {
                fleet,
                brain,
                reachable,
                base,
            } => Line::new(&id, &ts, "brain.reachable", Some(fleet), *base)
                .s("brain", brain)
                .b("reachable", *reachable)
                .end(),
            Ev::Mcp {
                fleet,
                brain,
                connected,
                base,
            } => Line::new(&id, &ts, "brain.mcp", Some(fleet), *base)
                .s("brain", brain)
                .b("connected", *connected)
                .end(),
        }
    }

    fn append(&mut self, line: String, week: &str, now: u64) {
        if line.len() > LINE_CAP {
            self.stats.dropped_long += 1;
            return;
        }
        let Some(f) = self.file.as_mut() else { return };
        if f.size + line.len() as u64 > APPEND_LIMIT {
            if self.capped_week.as_deref() != Some(week) {
                self.capped_week = Some(week.to_string());
                let capped = self.render(&Ev::Capped, now);
                self.write_raw(capped); // the one line written in the headroom above APPEND_LIMIT, so the reader sees why the week stops
            }
            self.stats.dropped_capped += 1;
            return;
        }
        self.write_raw(line);
    }

    fn write_raw(&mut self, line: String) {
        let Some(f) = self.file.as_mut() else { return };
        match f
            .file
            .write_all(line.as_bytes())
            .and_then(|_| f.file.flush())
        {
            Ok(()) => {
                f.size += line.len() as u64;
                self.stats.written += 1;
            }
            Err(_) => self.stats.write_errors += 1,
        }
    }
}

/// `events-YYYY-Www.jsonl` files only, sorted oldest first.
fn weekly_files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| {
                    n.strip_prefix("events-")
                        .and_then(|r| r.strip_suffix(".jsonl"))
                        .is_some_and(valid_week)
                })
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Keep `keep` weekly files in all, counting the current week's (which this run writes to): delete the oldest of the
/// others. Nothing else in the directory is touched.
fn prune(dir: &Path, keep: usize, current_week: &str) {
    let current = format!("events-{current_week}.jsonl");
    let others: Vec<String> = weekly_files(dir)
        .into_iter()
        .filter(|n| *n != current)
        .collect();
    let room = keep.saturating_sub(1);
    if others.len() > room {
        for n in &others[..others.len() - room] {
            let _ = fs::remove_file(dir.join(n));
        }
    }
}

/// The `events_week` read (design 8.1): the text of `events-<week>.jsonl`, or `None` when the file is missing or over
/// [`FILE_CAP`]. `week` must be `YYYY-Www`, so no other path can be named.
pub fn read_week(dir: &Path, week: &str) -> io::Result<Option<String>> {
    if !valid_week(week) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "week must look like 2026-W45",
        ));
    }
    let path = dir.join(format!("events-{week}.jsonl"));
    let file = match File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if file.metadata()?.len() > FILE_CAP {
        return Ok(None);
    }
    let mut text = String::new();
    file.take(FILE_CAP + 1).read_to_string(&mut text)?;
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(valid_name("lead-dev") && valid_name("junior_dev_1") && valid_name("a"));
        for bad in ["", "-x", "Lead", "a b", "a/b", "a\"b", &"x".repeat(65)] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert!(valid_app_version("0.2.0") && valid_app_version("1.0.0-rc.1+abc"));
        assert!(!valid_app_version("1.0 beta") && !valid_app_version(""));
    }

    #[test]
    fn statuses_and_errors() {
        assert_eq!(AgentStatus::parse("blocked"), AgentStatus::Blocked);
        assert_eq!(AgentStatus::parse("Thinking"), AgentStatus::Unknown);
        assert_eq!(
            BridgeError::classify(false, ""),
            BridgeError::SshUnreachable
        );
        assert_eq!(
            BridgeError::classify(true, "ssh: connect to host x port 22: Connection refused"),
            BridgeError::SshUnreachable
        );
        assert_eq!(
            BridgeError::classify(true, "root@x: Permission denied (publickey)."),
            BridgeError::SshAuth
        );
        assert_eq!(
            BridgeError::classify(true, "sudo: unknown user"),
            BridgeError::RemoteFailed
        );
    }
}
