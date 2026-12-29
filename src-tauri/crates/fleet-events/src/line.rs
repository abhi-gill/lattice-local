//! One line of the `events-stream` output (contract: `docs/tickets/LCC-18.md`, "The stream verb").
//!
//! Every line is a JSON object with `"v":1` and a `"type"`. The parser is strict about what it acts on (a version other than 1, a
//! fleet other than the one subscribed, an invalid pane id and an over-long line are errors) and forward compatible about what it
//! does not know (an unknown `type` or event kind is skipped, not an error). `title` is untrusted display text: control characters
//! are dropped and it is cut to [`TITLE_MAX`] characters.

use serde_json::Value;

/// The longest line the bridge forwards (it drops anything longer).
pub const LINE_MAX: usize = 4096;
pub const TITLE_MAX: usize = 200;
/// The only event the stream carries for status changes.
pub const STATUS_EVENT: &str = "pane.agent_status_changed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Idle,
    Working,
    Blocked,
    Done,
    Unknown,
}

impl Status {
    /// The string the fleet cache and the alert tracker use.
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Idle => "idle",
            Status::Working => "working",
            Status::Blocked => "blocked",
            Status::Done => "done",
            Status::Unknown => "unknown",
        }
    }

    /// The helper maps every other value to `unknown`; so does this.
    pub fn parse(s: &str) -> Status {
        match s {
            "idle" => Status::Idle,
            "working" => Status::Working,
            "blocked" => Status::Blocked,
            "done" => Status::Done,
            _ => Status::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusEvent {
    pub fleet: String,
    pub pane_id: String,
    pub status: Status,
    pub agent: Option<String>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndReason {
    /// A pane appeared, closed, exited or got an agent: reconnect at once.
    PaneSetChanged,
    /// The one-hour limit: reconnect.
    MaxDuration,
    ServerClosed,
    NoSession,
    Error,
    /// A reason this version does not know: treated like `error`.
    Other(String),
}

impl EndReason {
    fn parse(s: &str) -> EndReason {
        match s {
            "pane-set-changed" => EndReason::PaneSetChanged,
            "max-duration" => EndReason::MaxDuration,
            "server-closed" => EndReason::ServerClosed,
            "no-session" => EndReason::NoSession,
            "error" => EndReason::Error,
            other => EndReason::Other(other.chars().take(40).collect()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Hello {
        fleet: String,
        session: String,
        panes: Vec<String>,
    },
    Event(StatusEvent),
    Heartbeat,
    End(EndReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineError {
    TooLong,
    NotJson,
    NotAnObject,
    BadVersion,
    WrongFleet,
    BadPane,
    Missing,
}

/// A fleet or session or pane token as the bridge sends it: `[A-Za-z0-9:_.-]`, 1 to 128.
fn token_ok(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '.' | '-'))
}

/// `Ok(None)` for a valid line this version has no use for (an unknown type or event kind).
pub fn parse_line(line: &str, fleet: &str) -> Result<Option<Line>, LineError> {
    let line = line.trim_end_matches(['\n', '\r']);
    if line.len() > LINE_MAX {
        return Err(LineError::TooLong);
    }
    let v: Value = serde_json::from_str(line).map_err(|_| LineError::NotJson)?;
    let o = v.as_object().ok_or(LineError::NotAnObject)?;
    if o.get("v").and_then(Value::as_u64) != Some(1) {
        return Err(LineError::BadVersion);
    }
    let text = |k: &str| o.get(k).and_then(Value::as_str);
    match text("type") {
        Some("hello") => {
            if text("fleet") != Some(fleet) {
                return Err(LineError::WrongFleet);
            }
            let panes = o
                .get("panes")
                .and_then(Value::as_array)
                .ok_or(LineError::Missing)?
                .iter()
                .filter_map(Value::as_str)
                .filter(|p| token_ok(p, 64))
                .map(str::to_string)
                .collect();
            Ok(Some(Line::Hello {
                fleet: fleet.to_string(),
                session: text("session").unwrap_or("").chars().take(128).collect(),
                panes,
            }))
        }
        Some("event") => {
            if text("event") != Some(STATUS_EVENT) {
                return Ok(None);
            }
            if text("fleet") != Some(fleet) {
                return Err(LineError::WrongFleet);
            }
            let data = o
                .get("data")
                .and_then(Value::as_object)
                .ok_or(LineError::Missing)?;
            let pane_id = data
                .get("pane_id")
                .and_then(Value::as_str)
                .filter(|p| token_ok(p, 64))
                .ok_or(LineError::BadPane)?;
            let status = data
                .get("agent_status")
                .and_then(Value::as_str)
                .map(Status::parse)
                .unwrap_or(Status::Unknown);
            let clean = |k: &str, max: usize| {
                data.get(k).and_then(Value::as_str).map(|s| {
                    s.chars()
                        .filter(|c| !c.is_control())
                        .take(max)
                        .collect::<String>()
                })
            };
            Ok(Some(Line::Event(StatusEvent {
                fleet: fleet.to_string(),
                pane_id: pane_id.to_string(),
                status,
                agent: clean("agent", 64),
                title: clean("title", TITLE_MAX),
            })))
        }
        Some("heartbeat") => Ok(Some(Line::Heartbeat)),
        Some("end") => Ok(Some(Line::End(EndReason::parse(
            text("reason").unwrap_or("error"),
        )))),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_line_types() {
        assert_eq!(
            parse_line(
                r#"{"v":1,"type":"hello","fleet":"personal","session":"S","panes":["w5:p1","w5:p2"]}"#,
                "personal"
            ),
            Ok(Some(Line::Hello {
                fleet: "personal".into(),
                session: "S".into(),
                panes: vec!["w5:p1".into(), "w5:p2".into()]
            }))
        );
        assert_eq!(
            parse_line(r#"{"v":1,"type":"heartbeat","ts":1763230000}"#, "personal"),
            Ok(Some(Line::Heartbeat))
        );
        assert_eq!(
            parse_line(
                r#"{"v":1,"type":"end","reason":"pane-set-changed"}"#,
                "personal"
            ),
            Ok(Some(Line::End(EndReason::PaneSetChanged)))
        );
        let ev = parse_line(
            r#"{"v":1,"type":"event","event":"pane.agent_status_changed","fleet":"personal","data":{"pane_id":"w5:p1","workspace_id":"w5","agent_status":"blocked","agent":"claude","display_agent":"Claude","title":"T"}}"#,
            "personal",
        );
        assert_eq!(
            ev,
            Ok(Some(Line::Event(StatusEvent {
                fleet: "personal".into(),
                pane_id: "w5:p1".into(),
                status: Status::Blocked,
                agent: Some("claude".into()),
                title: Some("T".into()),
            })))
        );
    }

    #[test]
    fn every_end_reason_of_the_contract() {
        for (s, want) in [
            ("pane-set-changed", EndReason::PaneSetChanged),
            ("max-duration", EndReason::MaxDuration),
            ("server-closed", EndReason::ServerClosed),
            ("no-session", EndReason::NoSession),
            ("error", EndReason::Error),
            ("brand-new", EndReason::Other("brand-new".into())),
        ] {
            let l = format!(r#"{{"v":1,"type":"end","reason":"{s}"}}"#);
            assert_eq!(parse_line(&l, "f"), Ok(Some(Line::End(want))), "{s}");
        }
    }

    #[test]
    fn statuses_outside_the_enum_become_unknown() {
        for (s, want) in [
            ("idle", Status::Idle),
            ("working", Status::Working),
            ("blocked", Status::Blocked),
            ("done", Status::Done),
            ("unknown", Status::Unknown),
            ("exploding", Status::Unknown),
            ("", Status::Unknown),
            ("BLOCKED", Status::Unknown),
        ] {
            assert_eq!(Status::parse(s), want, "{s}");
            assert_eq!(Status::parse(want.as_str()), want);
        }
        let no_status = r#"{"v":1,"type":"event","event":"pane.agent_status_changed","fleet":"f","data":{"pane_id":"p1"}}"#;
        let Ok(Some(Line::Event(e))) = parse_line(no_status, "f") else {
            panic!()
        };
        assert_eq!(e.status, Status::Unknown);
    }

    #[test]
    fn unknown_types_and_event_kinds_are_skipped_not_errors() {
        assert_eq!(parse_line(r#"{"v":1,"type":"future"}"#, "f"), Ok(None));
        assert_eq!(parse_line(r#"{"v":1}"#, "f"), Ok(None));
        assert_eq!(
            parse_line(
                r#"{"v":1,"type":"event","event":"pane.created","fleet":"f","data":{}}"#,
                "f"
            ),
            Ok(None)
        );
    }

    #[test]
    fn malformed_lines_are_errors() {
        assert_eq!(parse_line("", "f"), Err(LineError::NotJson));
        assert_eq!(parse_line("not json", "f"), Err(LineError::NotJson));
        assert_eq!(parse_line("[1,2]", "f"), Err(LineError::NotAnObject));
        assert_eq!(
            parse_line(r#"{"type":"heartbeat"}"#, "f"),
            Err(LineError::BadVersion)
        );
        assert_eq!(
            parse_line(r#"{"v":2,"type":"heartbeat"}"#, "f"),
            Err(LineError::BadVersion)
        );
        assert_eq!(
            parse_line(r#"{"v":"1","type":"heartbeat"}"#, "f"),
            Err(LineError::BadVersion)
        );
        let long = format!(
            r#"{{"v":1,"type":"heartbeat","pad":"{}"}}"#,
            "x".repeat(LINE_MAX)
        );
        assert_eq!(parse_line(&long, "f"), Err(LineError::TooLong));
    }

    #[test]
    fn a_line_for_another_fleet_is_refused() {
        let hello = r#"{"v":1,"type":"hello","fleet":"other","session":"S","panes":[]}"#;
        assert_eq!(parse_line(hello, "personal"), Err(LineError::WrongFleet));
        let ev = r#"{"v":1,"type":"event","event":"pane.agent_status_changed","fleet":"other","data":{"pane_id":"p1","agent_status":"idle"}}"#;
        assert_eq!(parse_line(ev, "personal"), Err(LineError::WrongFleet));
    }

    #[test]
    fn pane_ids_are_validated() {
        for bad in ["", "a b", "a;b", "$(x)", "../x", &"p".repeat(65)] {
            let l = format!(
                r#"{{"v":1,"type":"event","event":"pane.agent_status_changed","fleet":"f","data":{{"pane_id":"{bad}","agent_status":"idle"}}}}"#
            );
            assert_eq!(parse_line(&l, "f"), Err(LineError::BadPane), "{bad:?}");
        }
        let missing = r#"{"v":1,"type":"event","event":"pane.agent_status_changed","fleet":"f","data":{"agent_status":"idle"}}"#;
        assert_eq!(parse_line(missing, "f"), Err(LineError::BadPane));
    }

    #[test]
    fn the_title_is_untrusted_display_text() {
        let l = r#"{"v":1,"type":"event","event":"pane.agent_status_changed","fleet":"f","data":{"pane_id":"p1","agent_status":"idle","title":"a\u001b[31mb\u0007c\nd"}}"#;
        let Ok(Some(Line::Event(e))) = parse_line(l, "f") else {
            panic!()
        };
        assert_eq!(e.title.as_deref(), Some("a[31mbcd"));
        let long = format!(
            r#"{{"v":1,"type":"event","event":"pane.agent_status_changed","fleet":"f","data":{{"pane_id":"p1","agent_status":"idle","title":"{}"}}}}"#,
            "t".repeat(3000)
        );
        let Ok(Some(Line::Event(e))) = parse_line(&long, "f") else {
            panic!()
        };
        assert_eq!(e.title.unwrap().chars().count(), TITLE_MAX);
    }

    #[test]
    fn a_trailing_newline_is_fine_and_non_string_fields_are_ignored() {
        assert_eq!(
            parse_line("{\"v\":1,\"type\":\"heartbeat\"}\r\n", "f"),
            Ok(Some(Line::Heartbeat))
        );
        let l = r#"{"v":1,"type":"event","event":"pane.agent_status_changed","fleet":"f","data":{"pane_id":"p1","agent_status":7,"agent":{"x":1},"title":null}}"#;
        let Ok(Some(Line::Event(e))) = parse_line(l, "f") else {
            panic!()
        };
        assert_eq!((e.status, e.agent, e.title), (Status::Unknown, None, None));
    }
}
