//! What the fleet bridge's wiring (LCC-14) relies on: snapshot mapping, the keychain host, settings, closure transport.

use fleet_alerts::*;
use std::cell::RefCell;

#[test]
fn a_readable_fleet_maps_its_agents_and_an_unreadable_one_maps_to_none() {
    let ok = FleetReading::from_parts("herd", true, [("dev", "blocked"), ("qa", "working")]);
    assert_eq!(
        ok,
        FleetReading::ok(
            "herd",
            vec![
                AgentObservation::new("dev", "blocked"),
                AgentObservation::new("qa", "working")
            ]
        )
    );
    // a stale roster handed in with readable=false is dropped, never used
    assert_eq!(
        FleetReading::from_parts("herd", false, [("dev", "blocked")]),
        FleetReading::failed("herd")
    );
}

#[test]
fn an_unreadable_fleet_never_clears_or_alerts_through_the_mapping() {
    let mut t = AlertTracker::new(TrackerConfig::default());
    let r = |readable, status| FleetReading::from_parts("herd", readable, [("dev", status)]);
    assert_eq!(t.tick(0, &[r(true, "blocked")]).len(), 1);
    assert!(t.tick(10_000, &[r(false, "working")]).is_empty());
    assert!(t.tick(1_000_000, &[r(false, "blocked")]).is_empty());
}

#[test]
fn host_names_the_server_without_scheme_port_or_path() {
    for (server, host) in [
        ("https://ntfy.example.org", "ntfy.example.org"),
        ("https://ntfy.example.org:8443/ntfy/", "ntfy.example.org"),
        ("https://10.0.0.5:8443", "10.0.0.5"),
        ("http://localhost:8080", "localhost"),
        ("http://[::1]:8080", "[::1]"),
        ("http://[::1]", "[::1]"),
    ] {
        assert_eq!(
            NtfyConfig::new(server, "t", true).unwrap().host(),
            host,
            "{server}"
        );
    }
}

#[test]
fn settings_validate_like_the_config_and_clamp_the_debounce() {
    let s = AlertSettings::new(
        true,
        "https://ntfy.example.org",
        "lattice-alerts",
        60,
        true,
        false,
    )
    .unwrap();
    assert!(s.ntfy.enabled());
    assert_eq!(
        s.tracker,
        TrackerConfig {
            debounce_ms: 60_000,
            alert_existing: true
        }
    );
    assert!(!s.allow_private_network);

    let low = AlertSettings::new(true, "https://n.example.org", "t", 0, false, false).unwrap();
    assert_eq!(low.tracker.debounce_ms, MIN_DEBOUNCE_S * 1000);
    let high =
        AlertSettings::new(true, "https://n.example.org", "t", 86_400, false, false).unwrap();
    assert_eq!(high.tracker.debounce_ms, MAX_DEBOUNCE_S * 1000);
    assert!(!high.tracker.alert_existing);

    assert!(AlertSettings::new(true, "http://n.example.org", "t", 60, true, false).is_err());
    assert!(
        AlertSettings::new(true, "https://n.example.org", "bad topic", 60, true, false).is_err()
    );
}

#[test]
fn a_closure_transport_sends_through_dispatch() {
    let cfg = NtfyConfig::new("https://ntfy.example.org", "t", true).unwrap();
    let seen = RefCell::new(Vec::new());
    let t = FnTransport(|r: &Request| {
        seen.borrow_mut().push(r.url.clone());
        if r.header("Title").is_some_and(|t| t.contains("bad")) {
            Err(SendError("HTTP 500".into()))
        } else {
            Ok(())
        }
    });
    let alert = |agent: &str| Alert {
        kind: AlertKind::Blocked,
        fleet: "herd".into(),
        agent: agent.into(),
    };
    let rep = dispatch(&cfg, None, &[alert("good"), alert("bad")], &t);
    assert_eq!(rep.sent, 1);
    assert_eq!(rep.failed.len(), 1);
    assert_eq!(rep.failed[0].1, "HTTP 500");
    assert_eq!(seen.borrow().len(), 2);
}

#[test]
fn the_test_request_says_it_is_a_test_and_carries_the_bearer_credential_like_an_alert() {
    let cfg = NtfyConfig::new("https://ntfy.example.org", "lattice-alerts", false).unwrap();
    let r = build_test_request(&cfg, None).unwrap();
    assert_eq!(r.method, "POST");
    assert_eq!(r.url, "https://ntfy.example.org/lattice-alerts");
    assert_eq!(r.header("Title"), Some("Lattice test alert"));
    assert_eq!(r.header("Authorization"), None);
    assert!(r.body.starts_with("This is a test from Lattice."));
    assert!(!r.body.contains("herd"), "a test names no fleet or agent");

    let token = ["tk", "-", &"z9".repeat(8)].concat(); // built at run time: no secret-like literal
    let r = build_test_request(&cfg, Some(&token)).unwrap();
    assert_eq!(
        r.header("Authorization"),
        Some(format!("Bearer {token}").as_str())
    );
    assert!(!format!("{r:?}").contains(&token));
    assert_eq!(
        build_test_request(&cfg, Some("has space")).unwrap_err(),
        BuildError::Token
    );
}
