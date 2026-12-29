//! The one entry point: `notify(registry, channel, event, token, transport)`.

use crate::registry::{ChannelId, Notifications};
use fleet_alerts::{
    alert_message, assemble_request, clean_text, Alert, AlertKind, Request, Transport,
};

/// What happened. Message text is plain words, never ids or JSON (the ntfy message standard, LCC-15).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Blocked {
        fleet: String,
        agent: String,
    },
    Cleared {
        fleet: String,
        agent: String,
    },
    /// "Send test": always sent, even when the channel is off.
    Test,
    /// Anything else (a job, a backup): a plain title, one to three plain lines, and whether it went well.
    Custom {
        title: String,
        lines: Vec<String>,
        ok: bool,
    },
}

impl From<&Alert> for Event {
    fn from(a: &Alert) -> Self {
        match a.kind {
            AlertKind::Blocked => Event::Blocked {
                fleet: a.fleet.clone(),
                agent: a.agent.clone(),
            },
            AlertKind::Cleared => Event::Cleared {
                fleet: a.fleet.clone(),
                agent: a.agent.clone(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifyError {
    /// No valid server or topic. The message names no value.
    Config(String),
    /// The token is empty, too long or not printable ASCII.
    Token,
    Send(String),
}

impl std::fmt::Display for NotifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotifyError::Config(m) | NotifyError::Send(m) => write!(f, "{m}"),
            NotifyError::Token => write!(f, "the ntfy token is not usable"),
        }
    }
}

impl std::error::Error for NotifyError {}

fn priority(channel: ChannelId, event: &Event) -> u8 {
    match (channel, event) {
        (ChannelId::Infra, Event::Custom { ok: false, .. }) => 4,
        (ChannelId::Attention, Event::Custom { ok: false, .. }) => 5,
        _ => channel.default_priority(),
    }
}

fn message(channel: ChannelId, event: &Event) -> (String, &'static str, String) {
    match event {
        Event::Blocked { fleet, agent } | Event::Cleared { fleet, agent } => {
            let kind = if matches!(event, Event::Blocked { .. }) {
                AlertKind::Blocked
            } else {
                AlertKind::Cleared
            };
            alert_message(&Alert {
                kind,
                fleet: fleet.clone(),
                agent: agent.clone(),
            })
        }
        Event::Test => (
            "Lattice test alert".to_string(),
            "white_check_mark",
            format!(
                "This is a test from Lattice.\nMessages on the {} channel will arrive on this topic.",
                channel.as_str()
            ),
        ),
        Event::Custom { title, lines, ok } => {
            let title = clean_text(title);
            let title = if title.trim().is_empty() {
                "Lattice".to_string()
            } else {
                title
            };
            let body = lines
                .iter()
                .take(3)
                .map(|l| clean_text(l))
                .filter(|l| !l.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            let tag = match (ok, channel) {
                (true, _) => "white_check_mark",
                (false, ChannelId::Attention) => "rotating_light",
                (false, _) => "warning",
            };
            (title, tag, body)
        }
    }
}

/// Build the request for `event` on `channel`. `Ok(None)`: the channel is off (a `Test` ignores that). No click link and no
/// actions: the app registers no deep-link scheme (docs/tickets/LCC-17.md).
pub fn build(
    registry: &Notifications,
    channel: ChannelId,
    event: &Event,
    token: Option<&str>,
) -> Result<Option<Request>, NotifyError> {
    let cfg = registry.ntfy_config(channel).map_err(NotifyError::Config)?;
    if !cfg.enabled() && !matches!(event, Event::Test) {
        return Ok(None);
    }
    let (title, tag, body) = message(channel, event);
    let priority = priority(channel, event).to_string();
    assemble_request(&cfg, title, tag, &priority, body, token)
        .map(Some)
        .map_err(|_| NotifyError::Token)
}

/// Build and send. `Ok(true)` sent, `Ok(false)` the channel is off (nothing sent).
pub fn notify(
    registry: &Notifications,
    channel: ChannelId,
    event: &Event,
    token: Option<&str>,
    transport: &dyn Transport,
) -> Result<bool, NotifyError> {
    match build(registry, channel, event, token)? {
        None => Ok(false),
        Some(req) => transport
            .send(&req)
            .map(|()| true)
            .map_err(|e| NotifyError::Send(e.to_string())),
    }
}

/// The channel a real alert of this kind goes to: blocked to attention, cleared to status. The one place that mapping lives.
pub fn channel_for(kind: AlertKind) -> ChannelId {
    match kind {
        AlertKind::Blocked => ChannelId::Attention,
        AlertKind::Cleared => ChannelId::Status,
    }
}

/// One step of [`simulate_blocked`]: the channel it was sent on and what [`notify`] answered.
#[derive(Debug)]
pub struct SimulatedStep {
    pub channel: ChannelId,
    pub result: Result<bool, NotifyError>,
}

/// The "Simulate blocked agent" check: a Blocked, then a Cleared, for one named agent, each through [`notify`] on the channel
/// a real alert of that kind uses. A channel that is on really sends; a channel that is off sends nothing and says so.
/// `token` gives the credential for a channel, as the real sender does.
pub fn simulate_blocked(
    registry: &Notifications,
    fleet: &str,
    agent: &str,
    token: &dyn Fn(ChannelId) -> Option<String>,
    transport: &dyn Transport,
) -> Vec<SimulatedStep> {
    [AlertKind::Blocked, AlertKind::Cleared]
        .into_iter()
        .map(|kind| {
            let channel = channel_for(kind);
            let alert = Alert {
                kind,
                fleet: fleet.to_string(),
                agent: agent.to_string(),
            };
            let token = token(channel);
            let result = notify(
                registry,
                channel,
                &Event::from(&alert),
                token.as_deref(),
                transport,
            );
            SimulatedStep { channel, result }
        })
        .collect()
}
