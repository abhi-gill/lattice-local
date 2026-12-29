//! Request building and the `Transport` seam. Message text is fleet, agent and state only: never a cwd,
//! a title or terminal contents, which the alert type does not even carry. Text follows the ntfy message
//! standard: a plain-words title, one to three plain body lines (no ids, no JSON), priority 2 routine,
//! 3 info, 4 an agent is blocked, and a `warning` / `white_check_mark` tag.

use crate::config::NtfyConfig;
use crate::tracker::{Alert, AlertKind};
use std::fmt;

/// Longest fleet or agent name placed in a header or body.
const NAME_MAX: usize = 64;
/// Longest bearer token accepted (ntfy tokens are ~32 characters).
const TOKEN_MAX: usize = 256;

/// One outgoing HTTP request, fully built. `Debug` redacts the Authorization value.
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let headers: Vec<(&str, &str)> = self
            .headers
            .iter()
            .map(|(k, v)| {
                let v = if k.eq_ignore_ascii_case("authorization") {
                    "<redacted>"
                } else {
                    v.as_str()
                };
                (k.as_str(), v)
            })
            .collect();
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &headers)
            .field("body", &self.body)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildError {
    /// Token empty, too long, or not printable ASCII without spaces. Never includes the token itself.
    Token,
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ntfy token is empty, too long, or has characters outside printable ASCII"
        )
    }
}

impl std::error::Error for BuildError {}

/// Keep `[A-Za-z0-9 ._:/-]`, replace everything else (controls, newlines, non-ASCII) with `_`, cap the length.
pub fn clean_text(s: &str) -> String {
    s.chars()
        .take(NAME_MAX)
        .map(|c| {
            if c.is_ascii_alphanumeric() || " ._:/-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The plain-words text of an alert: `(title, tag, body)`. Shared by `build_request` and the channel `notify` entry point.
pub fn alert_message(alert: &Alert) -> (String, &'static str, String) {
    let fleet = clean_text(&alert.fleet);
    let agent = clean_text(&alert.agent);
    let agent = if agent.trim().is_empty() {
        "An agent".to_string()
    } else {
        agent
    };
    match alert.kind {
        AlertKind::Blocked => (
            format!("{agent} is blocked"),
            "warning",
            format!(
                "It has stopped and is waiting for you.\nOpen Lattice to see what it needs.\nFleet: {fleet}"
            ),
        ),
        AlertKind::Cleared => (
            format!("{agent} is working again"),
            "white_check_mark",
            format!("It is no longer blocked.\nFleet: {fleet}"),
        ),
    }
}

/// Build the request for `alert`. `token` is the optional bearer token from the keychain.
pub fn build_request(
    cfg: &NtfyConfig,
    alert: &Alert,
    token: Option<&str>,
) -> Result<Request, BuildError> {
    let (title, tags, body) = alert_message(alert);
    let priority = match alert.kind {
        AlertKind::Blocked => "4",
        AlertKind::Cleared => "2",
    };
    assemble_request(cfg, title, tags, priority, body, token)
}

/// The "send test alert" message of the settings UI: says plainly that it is a test and names no fleet or agent.
pub fn build_test_request(cfg: &NtfyConfig, token: Option<&str>) -> Result<Request, BuildError> {
    assemble_request(
        cfg,
        "Lattice test alert".to_string(),
        "white_check_mark",
        "3",
        "This is a test from Lattice.\nAlerts for blocked agents will arrive on this topic."
            .to_string(),
        token,
    )
}

/// The one place headers are set: `Title`, `Tags`, `Priority` and the optional bearer token.
pub fn assemble_request(
    cfg: &NtfyConfig,
    title: String,
    tags: &str,
    priority: &str,
    body: String,
    token: Option<&str>,
) -> Result<Request, BuildError> {
    let mut headers = vec![
        ("Title".to_string(), title),
        ("Tags".to_string(), tags.to_string()),
        ("Priority".to_string(), priority.to_string()),
    ];
    if let Some(t) = token {
        let ok = !t.is_empty() && t.len() <= TOKEN_MAX && t.bytes().all(|b| b.is_ascii_graphic());
        if !ok {
            return Err(BuildError::Token);
        }
        headers.push(("Authorization".to_string(), format!("Bearer {t}")));
    }
    Ok(Request {
        method: "POST",
        url: cfg.url(),
        headers,
        body,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendError(pub String);

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for SendError {}

/// The one thing the real sender must do. The bridge implements it with the workspace's reqwest 0.13
/// client (no redirects); tests use a fake.
pub trait Transport {
    fn send(&self, request: &Request) -> Result<(), SendError>;
}

/// A `Transport` made of a closure, so the bridge can send with an HTTP client whose type it never has to name.
pub struct FnTransport<F>(pub F);

impl<F: Fn(&Request) -> Result<(), SendError>> Transport for FnTransport<F> {
    fn send(&self, request: &Request) -> Result<(), SendError> {
        (self.0)(request)
    }
}

/// What happened to a batch of alerts.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DispatchReport {
    pub sent: usize,
    /// Alerts that could not be built or sent, as `(alert, reason)`. They are not retried here: the
    /// tracker has already moved on, so a retry policy is the bridge's call.
    pub failed: Vec<(Alert, String)>,
}

/// Send every alert through `transport`. Does nothing when the config is disabled.
pub fn dispatch(
    cfg: &NtfyConfig,
    token: Option<&str>,
    alerts: &[Alert],
    transport: &dyn Transport,
) -> DispatchReport {
    let mut report = DispatchReport::default();
    if !cfg.enabled() {
        return report;
    }
    for alert in alerts {
        let result = build_request(cfg, alert, token)
            .map_err(|e| e.to_string())
            .and_then(|req| transport.send(&req).map_err(|e| e.to_string()));
        match result {
            Ok(()) => report.sent += 1,
            Err(why) => report.failed.push((alert.clone(), why)),
        }
    }
    report
}
