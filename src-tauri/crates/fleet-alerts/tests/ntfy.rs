//! `NtfyConfig` validation, request building and `dispatch` through a fake transport.

use fleet_alerts::*;
use std::cell::RefCell;

fn cfg() -> NtfyConfig {
    NtfyConfig::new("https://ntfy.example.org", "lattice-alerts", true).unwrap()
}

fn blocked(agent: &str) -> Alert {
    Alert {
        kind: AlertKind::Blocked,
        fleet: "herd".into(),
        agent: agent.into(),
    }
}

fn cleared(agent: &str) -> Alert {
    Alert {
        kind: AlertKind::Cleared,
        fleet: "herd".into(),
        agent: agent.into(),
    }
}

#[test]
fn accepts_https_servers_and_normalises_them() {
    for (input, want) in [
        ("https://ntfy.example.org", "https://ntfy.example.org"),
        ("https://ntfy.example.org/", "https://ntfy.example.org"),
        (
            "https://ntfy.example.org:8443",
            "https://ntfy.example.org:8443",
        ),
        ("https://example.org/ntfy/", "https://example.org/ntfy"),
        ("https://10.0.0.5", "https://10.0.0.5"),
    ] {
        assert_eq!(
            NtfyConfig::new(input, "t", true).unwrap().server(),
            want,
            "{input}"
        );
    }
}

#[test]
fn http_is_accepted_only_for_loopback() {
    for ok in [
        "http://localhost:8080",
        "http://127.0.0.1",
        "http://127.0.0.1:9",
        "http://[::1]:8080",
    ] {
        assert!(NtfyConfig::new(ok, "t", true).is_ok(), "{ok}");
    }
    for bad in [
        "http://ntfy.example.org",
        "http://127.0.0.1.evil.example",
        "http://localhost.evil.example",
        "http://10.0.0.5",
    ] {
        assert!(
            matches!(NtfyConfig::new(bad, "t", true), Err(ConfigError::Server(_))),
            "{bad}"
        );
    }
}

#[test]
fn rejects_malformed_servers() {
    for bad in [
        "",
        "ntfy.example.org",
        "ftp://ntfy.example.org",
        "https://",
        "https:///path",
        "https://user@ntfy.example.org",
        "https://user:pw@ntfy.example.org",
        "https://ntfy.example.org?x=1",
        "https://ntfy.example.org#frag",
        "https://ntfy.example.org/a b",
        "https://ntfy.example.org/a//b",
        "https://ntfy.example.org/%2e%2e",
        "https://ntfy .example.org",
        "https://ntfy.example.org\n",
        "https://ntfy.example.org:",
        "https://ntfy.example.org:0",
        "https://ntfy.example.org:65536",
        "https://ntfy.example.org:80a",
        "https://ntfy.example.org:+80",
        "https://ntfy.example.org:-80",
        "http://localhost:+80",
        "https://.example.org",
        "https://example..org",
        "https://exa_mple.org",
        "https://[2001:db8::1]",
        "https://[::1",
        "HTTPS://ntfy.example.org",
    ] {
        assert!(
            NtfyConfig::new(bad, "t", true).is_err(),
            "should reject {bad:?}"
        );
    }
}

#[test]
fn topic_charset_and_length() {
    for ok in ["a", "Z", "lattice_alerts-01", &"x".repeat(64)] {
        assert!(
            NtfyConfig::new("https://n.example.org", ok, true).is_ok(),
            "{ok}"
        );
    }
    for bad in [
        "",
        "has space",
        "a/b",
        "a.b",
        "a\nb",
        "ünï",
        "a?b",
        "a#b",
        "..",
        &"x".repeat(65),
    ] {
        assert_eq!(
            NtfyConfig::new("https://n.example.org", bad, true),
            Err(ConfigError::Topic),
            "{bad:?}"
        );
    }
}

#[test]
fn url_joins_server_and_topic() {
    assert_eq!(cfg().url(), "https://ntfy.example.org/lattice-alerts");
    let c = NtfyConfig::new("https://example.org/ntfy/", "t1", false).unwrap();
    assert_eq!(c.url(), "https://example.org/ntfy/t1");
    assert!(!c.enabled());
}

#[test]
fn blocked_request_shape() {
    let r = build_request(&cfg(), &blocked("dev"), None).unwrap();
    assert_eq!(r.method, "POST");
    assert_eq!(r.url, "https://ntfy.example.org/lattice-alerts");
    assert_eq!(r.header("Title"), Some("dev is blocked"));
    assert_eq!(r.header("Tags"), Some("warning"));
    assert_eq!(r.header("Priority"), Some("4"));
    assert_eq!(r.header("Authorization"), None);
    assert_eq!(
        r.body,
        "It has stopped and is waiting for you.\nOpen Lattice to see what it needs.\nFleet: herd"
    );
    assert!(r.header("Click").is_none() && r.header("Actions").is_none());
}

/// The standard: 1 to 3 plain body lines, and no ids, JSON or dashed separators.
fn assert_plain_body(body: &str) {
    let lines = body.lines().count();
    assert!((1..=3).contains(&lines), "{lines} lines: {body:?}");
    assert!(!body.contains(['{', '}', '[', ']', '=']), "{body:?}");
    assert!(!body.contains("---"), "{body:?}");
}

#[test]
fn blocked_message_follows_the_ntfy_standard() {
    let r = build_request(&cfg(), &blocked("dev"), None).unwrap();
    assert!(!r.header("Title").unwrap().starts_with("Lattice"));
    assert_eq!(r.header("Priority"), Some("4"));
    assert_eq!(r.header("Tags"), Some("warning"));
    assert_plain_body(&r.body);
}

#[test]
fn cleared_message_follows_the_ntfy_standard() {
    let r = build_request(&cfg(), &cleared("dev"), None).unwrap();
    assert_eq!(r.header("Title"), Some("dev is working again"));
    assert_eq!(r.header("Priority"), Some("2"));
    assert_eq!(r.header("Tags"), Some("white_check_mark"));
    assert_eq!(r.body, "It is no longer blocked.\nFleet: herd");
    assert_plain_body(&r.body);
    assert!(r.header("Click").is_none() && r.header("Actions").is_none());
}

#[test]
fn an_empty_agent_name_falls_back_to_an_agent() {
    for name in ["", "   ", "\r\n"] {
        let b = build_request(&cfg(), &blocked(name), None).unwrap();
        let expect = if name == "\r\n" {
            "__ is blocked"
        } else {
            "An agent is blocked"
        };
        assert_eq!(b.header("Title"), Some(expect), "{name:?}");
    }
    let b = build_request(&cfg(), &blocked(""), None).unwrap();
    assert_eq!(b.header("Title"), Some("An agent is blocked"));
    let c = build_request(&cfg(), &cleared(""), None).unwrap();
    assert_eq!(c.header("Title"), Some("An agent is working again"));
}

#[test]
fn test_message_follows_the_ntfy_standard() {
    let r = build_test_request(&cfg(), None).unwrap();
    assert_eq!(r.method, "POST");
    assert_eq!(r.url, "https://ntfy.example.org/lattice-alerts");
    assert_eq!(r.header("Title"), Some("Lattice test alert"));
    assert_eq!(r.header("Priority"), Some("3"));
    assert_eq!(r.header("Tags"), Some("white_check_mark"));
    assert_eq!(
        r.body,
        "This is a test from Lattice.\nAlerts for blocked agents will arrive on this topic."
    );
    assert_plain_body(&r.body);
    assert!(!r.body.contains("herd"), "a test names no fleet or agent");
}

#[test]
fn the_topic_and_server_come_from_the_config_not_from_the_message_code() {
    let other = NtfyConfig::new("https://ntfy.other.example", "other-topic", true).unwrap();
    for r in [
        build_request(&other, &blocked("dev"), None).unwrap(),
        build_request(&other, &cleared("dev"), None).unwrap(),
        build_test_request(&other, None).unwrap(),
    ] {
        assert_eq!(r.url, "https://ntfy.other.example/other-topic");
    }
}

#[test]
fn bearer_token_goes_in_authorization_and_never_in_debug_output() {
    let token = ["tk", "_", &"a1".repeat(10)].concat(); // built at run time: no secret-like literal
    let r = build_request(&cfg(), &blocked("dev"), Some(&token)).unwrap();
    assert_eq!(
        r.header("authorization"),
        Some(format!("Bearer {token}").as_str())
    );
    let dbg = format!("{r:?}");
    assert!(!dbg.contains(&token), "{dbg}");
    assert!(dbg.contains("<redacted>"));
}

#[test]
fn bad_tokens_are_rejected_without_echoing_them() {
    for bad in [
        "",
        "has space",
        "line\nbreak",
        "tab\t",
        "ünï",
        &"x".repeat(257),
    ] {
        let err = build_request(&cfg(), &blocked("dev"), Some(bad)).unwrap_err();
        assert_eq!(err, BuildError::Token);
        assert!(!err.to_string().contains(bad) || bad.is_empty());
    }
}

#[test]
fn names_are_sanitised_and_length_limited_in_headers_and_body() {
    let nasty = "dev\r\nX-Evil: 1\u{7}\u{1b}[31m ünï";
    let r = build_request(&cfg(), &blocked(nasty), None).unwrap();
    for (k, v) in &r.headers {
        assert!(
            v.bytes().all(|b| b == b' ' || b.is_ascii_graphic()),
            "{k}: {v:?}"
        );
    }
    // The body is deliberately multi-line, but a name can add no line break or control character.
    assert_eq!(r.body.lines().count(), 3, "{:?}", r.body);
    assert!(!r.body.contains(['\r', '\u{7}', '\u{1b}']), "{:?}", r.body);
    assert!(!r.body.contains("ünï"));

    let long = "n".repeat(500);
    let r = build_request(&cfg(), &blocked(&long), None).unwrap();
    assert!(r.header("Title").unwrap().len() < 100);
    assert!(r.body.len() < 200);
}

#[test]
fn a_message_carries_fleet_agent_and_state_only() {
    // The Alert type has no cwd/title/terminal field, so there is nothing to leak: pin the exact text.
    let r = build_request(&cfg(), &blocked("dev"), None).unwrap();
    let text = format!(
        "{} {}",
        r.headers
            .iter()
            .map(|(_, v)| v.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        r.body
    );
    assert_eq!(
        text,
        "dev is blocked warning 4 It has stopped and is waiting for you.\nOpen Lattice to see what it needs.\nFleet: herd"
    );
}

struct Fake {
    sent: RefCell<Vec<Request>>,
    fail_on: Option<&'static str>,
}

impl Transport for Fake {
    fn send(&self, req: &Request) -> Result<(), SendError> {
        if self
            .fail_on
            .is_some_and(|a| req.header("Title").is_some_and(|t| t.contains(a)))
        {
            return Err(SendError("connection refused".into()));
        }
        self.sent.borrow_mut().push(req.clone());
        Ok(())
    }
}

#[test]
fn dispatch_sends_each_alert_through_the_transport() {
    let fake = Fake {
        sent: RefCell::new(vec![]),
        fail_on: None,
    };
    let rep = dispatch(&cfg(), Some("tk"), &[blocked("dev"), cleared("qa")], &fake);
    assert_eq!(
        rep,
        DispatchReport {
            sent: 2,
            failed: vec![]
        }
    );
    let sent = fake.sent.borrow();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].header("Title"), Some("qa is working again"));
    assert_eq!(sent[0].header("Authorization"), Some("Bearer tk"));
}

#[test]
fn dispatch_is_a_no_op_when_disabled() {
    let off = NtfyConfig::new("https://ntfy.example.org", "t", false).unwrap();
    let fake = Fake {
        sent: RefCell::new(vec![]),
        fail_on: None,
    };
    assert_eq!(
        dispatch(&off, None, &[blocked("dev")], &fake),
        DispatchReport::default()
    );
    assert!(fake.sent.borrow().is_empty());
}

#[test]
fn dispatch_reports_failures_and_keeps_going() {
    let fake = Fake {
        sent: RefCell::new(vec![]),
        fail_on: Some("bad is blocked"),
    };
    let rep = dispatch(&cfg(), None, &[blocked("bad"), blocked("good")], &fake);
    assert_eq!(rep.sent, 1);
    assert_eq!(rep.failed.len(), 1);
    assert_eq!(rep.failed[0].0.agent, "bad");
    assert_eq!(rep.failed[0].1, "connection refused");
}

#[test]
fn dispatch_reports_a_bad_token_per_alert_without_sending() {
    let fake = Fake {
        sent: RefCell::new(vec![]),
        fail_on: None,
    };
    let rep = dispatch(&cfg(), Some("bad token"), &[blocked("dev")], &fake);
    assert_eq!(rep.sent, 0);
    assert_eq!(rep.failed.len(), 1);
    assert!(!rep.failed[0].1.contains("bad token"));
    assert!(fake.sent.borrow().is_empty());
}
