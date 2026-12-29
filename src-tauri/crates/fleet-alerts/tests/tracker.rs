//! Scripted snapshot sequences, one per rule in the tracker's docs. Times are in seconds * 1000.

use fleet_alerts::*;

const S: u64 = 1000;

fn a(name: &str, status: &str) -> AgentObservation {
    AgentObservation::new(name, status)
}

fn ok(fleet: &str, agents: &[(&str, &str)]) -> FleetReading {
    FleetReading::ok(fleet, agents.iter().map(|(n, s)| a(n, s)).collect())
}

fn alert(kind: AlertKind, fleet: &str, agent: &str) -> Alert {
    Alert {
        kind,
        fleet: fleet.into(),
        agent: agent.into(),
    }
}

fn blocked(fleet: &str, agent: &str) -> Alert {
    alert(AlertKind::Blocked, fleet, agent)
}

fn cleared(fleet: &str, agent: &str) -> Alert {
    alert(AlertKind::Cleared, fleet, agent)
}

fn tracker() -> AlertTracker {
    AlertTracker::new(TrackerConfig::default())
}

/// Run `ticks` of (seconds, readings) and return the alerts of each tick.
fn run(t: &mut AlertTracker, ticks: &[(u64, Vec<FleetReading>)]) -> Vec<Vec<Alert>> {
    ticks.iter().map(|(secs, r)| t.tick(secs * S, r)).collect()
}

#[test]
fn default_window_is_sixty_seconds() {
    assert_eq!(TrackerConfig::default().debounce_ms, 60_000);
    assert_eq!(DEFAULT_DEBOUNCE_MS, 60_000);
}

#[test]
fn entering_blocked_alerts_once_and_staying_blocked_is_silent() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (0, vec![ok("herd", &[("dev", "working")])]),
            (5, vec![ok("herd", &[("dev", "blocked")])]),
            (10, vec![ok("herd", &[("dev", "blocked")])]),
            (500, vec![ok("herd", &[("dev", "blocked")])]),
        ],
    );
    assert_eq!(
        out,
        vec![vec![], vec![blocked("herd", "dev")], vec![], vec![]]
    );
}

#[test]
fn leaving_blocked_alerts_cleared_once_after_the_window() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (0, vec![ok("herd", &[("dev", "blocked")])]),
            (10, vec![ok("herd", &[("dev", "working")])]),
            (69, vec![ok("herd", &[("dev", "working")])]), // 59 s out of blocked: not yet
            (70, vec![ok("herd", &[("dev", "working")])]), // 60 s: Cleared
            (200, vec![ok("herd", &[("dev", "idle")])]),
        ],
    );
    assert_eq!(
        out,
        vec![
            vec![blocked("herd", "dev")],
            vec![],
            vec![],
            vec![cleared("herd", "dev")],
            vec![]
        ]
    );
    assert_eq!(t.outstanding(), 0);
}

#[test]
fn a_clear_shorter_than_the_window_sends_nothing_and_does_not_re_alert() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (0, vec![ok("herd", &[("dev", "blocked")])]),
            (10, vec![ok("herd", &[("dev", "working")])]),
            (30, vec![ok("herd", &[("dev", "blocked")])]), // back inside the window
            (31, vec![ok("herd", &[("dev", "blocked")])]),
        ],
    );
    assert_eq!(
        out,
        vec![vec![blocked("herd", "dev")], vec![], vec![], vec![]]
    );
    assert_eq!(t.outstanding(), 1);
}

#[test]
fn repeated_flapping_inside_the_window_stays_silent_then_clears_once() {
    let mut t = tracker();
    let mut all = Vec::new();
    for i in 0..10u64 {
        let status = if i % 2 == 0 { "blocked" } else { "working" };
        all.extend(t.tick(i * 10 * S, &[ok("herd", &[("dev", status)])]));
    }
    // blocked at 0, 20, ... 80; working at 10, ..., 90: never 60 s continuous out of blocked.
    assert_eq!(all, vec![blocked("herd", "dev")]);
    all.clear();
    all.extend(t.tick(100 * S, &[ok("herd", &[("dev", "working")])]));
    all.extend(t.tick(160 * S, &[ok("herd", &[("dev", "working")])]));
    assert_eq!(all, vec![cleared("herd", "dev")]);
}

#[test]
fn blocking_again_after_a_cleared_alert_is_a_new_alert() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (0, vec![ok("herd", &[("dev", "blocked")])]),
            (10, vec![ok("herd", &[("dev", "working")])]),
            (80, vec![ok("herd", &[("dev", "working")])]),
            (90, vec![ok("herd", &[("dev", "blocked")])]),
        ],
    );
    assert_eq!(
        out,
        vec![
            vec![blocked("herd", "dev")],
            vec![],
            vec![cleared("herd", "dev")],
            vec![blocked("herd", "dev")]
        ]
    );
}

#[test]
fn a_zero_window_clears_on_the_first_unblocked_tick() {
    let mut t = AlertTracker::new(TrackerConfig {
        debounce_ms: 0,
        alert_existing: true,
    });
    let out = run(
        &mut t,
        &[
            (0, vec![ok("herd", &[("dev", "blocked")])]),
            (1, vec![ok("herd", &[("dev", "working")])]),
        ],
    );
    assert_eq!(
        out,
        vec![vec![blocked("herd", "dev")], vec![cleared("herd", "dev")]]
    );
}

#[test]
fn a_vanished_agent_is_never_reported_cleared() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (
                0,
                vec![ok("herd", &[("dev", "blocked"), ("qa", "working")])],
            ),
            (10, vec![ok("herd", &[("qa", "working")])]), // dev left the roster
            (500, vec![ok("herd", &[("qa", "working")])]),
        ],
    );
    assert_eq!(out, vec![vec![blocked("herd", "dev")], vec![], vec![]]);
    assert_eq!(
        t.outstanding(),
        0,
        "state is dropped after one window, silently"
    );
}

#[test]
fn an_agent_that_reappears_blocked_inside_the_window_does_not_re_alert() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (0, vec![ok("herd", &[("dev", "blocked")])]),
            (10, vec![ok("herd", &[])]),
            (40, vec![ok("herd", &[("dev", "blocked")])]),
        ],
    );
    assert_eq!(out, vec![vec![blocked("herd", "dev")], vec![], vec![]]);
}

#[test]
fn an_agent_that_reappears_blocked_after_the_window_alerts_again() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (0, vec![ok("herd", &[("dev", "blocked")])]),
            (10, vec![ok("herd", &[])]),
            (80, vec![ok("herd", &[])]), // 70 s gone: forgotten
            (90, vec![ok("herd", &[("dev", "blocked")])]),
        ],
    );
    assert_eq!(
        out,
        vec![
            vec![blocked("herd", "dev")],
            vec![],
            vec![],
            vec![blocked("herd", "dev")]
        ]
    );
}

#[test]
fn a_failed_fleet_read_clears_nothing_and_does_not_age_state() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (0, vec![ok("herd", &[("dev", "blocked")])]),
            (10, vec![FleetReading::failed("herd")]),
            (1000, vec![FleetReading::failed("herd")]), // a long outage
            (1010, vec![ok("herd", &[("dev", "blocked")])]), // recovered, still blocked: same block
        ],
    );
    assert_eq!(
        out,
        vec![vec![blocked("herd", "dev")], vec![], vec![], vec![]]
    );
}

#[test]
fn an_outage_does_not_count_towards_the_clear_window() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (0, vec![ok("herd", &[("dev", "blocked")])]),
            (10, vec![ok("herd", &[("dev", "working")])]), // Clearing since 10
            (20, vec![FleetReading::failed("herd")]),
            (1000, vec![ok("herd", &[("dev", "working")])]), // first observation after the outage
            (1059, vec![ok("herd", &[("dev", "working")])]), // 59 s observed: not yet
            (1060, vec![ok("herd", &[("dev", "working")])]), // a full window observed
        ],
    );
    assert_eq!(
        out,
        vec![
            vec![blocked("herd", "dev")],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![cleared("herd", "dev")]
        ]
    );
}

#[test]
fn a_fleet_missing_from_the_tick_pauses_the_clear_window_too() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (
                0,
                vec![ok("a", &[("dev", "blocked")]), ok("b", &[("qa", "idle")])],
            ),
            (
                10,
                vec![ok("a", &[("dev", "working")]), ok("b", &[("qa", "idle")])],
            ),
            (20, vec![ok("b", &[("qa", "idle")])]), // fleet a not listed
            (
                1000,
                vec![ok("a", &[("dev", "working")]), ok("b", &[("qa", "idle")])],
            ),
            (
                1060,
                vec![ok("a", &[("dev", "working")]), ok("b", &[("qa", "idle")])],
            ),
        ],
    );
    assert_eq!(out[3], vec![]);
    assert_eq!(out[4], vec![cleared("a", "dev")]);
}

#[test]
fn an_unknown_status_does_not_count_towards_the_clear_window() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (0, vec![ok("herd", &[("dev", "blocked")])]),
            (10, vec![ok("herd", &[("dev", "working")])]), // Clearing since 10
            (20, vec![ok("herd", &[("dev", "unknown")])]),
            (1000, vec![ok("herd", &[("dev", "working")])]),
            (1059, vec![ok("herd", &[("dev", "working")])]),
            (1060, vec![ok("herd", &[("dev", "working")])]),
        ],
    );
    assert_eq!(
        out,
        vec![
            vec![blocked("herd", "dev")],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![cleared("herd", "dev")]
        ]
    );
}

#[test]
fn an_empty_status_pauses_the_window_like_unknown() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (0, vec![ok("herd", &[("dev", "blocked")])]),
            (10, vec![ok("herd", &[("dev", "working")])]),
            (20, vec![ok("herd", &[("dev", "")])]),
            (1000, vec![ok("herd", &[("dev", "working")])]),
        ],
    );
    assert_eq!(out[3], vec![]);
}

#[test]
fn an_agent_back_from_the_roster_restarts_a_clear_window_in_progress() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (0, vec![ok("herd", &[("dev", "blocked")])]),
            (10, vec![ok("herd", &[("dev", "working")])]), // Clearing since 10
            (20, vec![ok("herd", &[])]),                   // gone
            (50, vec![ok("herd", &[("dev", "working")])]), // back, within a window of its last sighting
            (109, vec![ok("herd", &[("dev", "working")])]),
            (110, vec![ok("herd", &[("dev", "working")])]),
        ],
    );
    assert_eq!(out[3], vec![]);
    assert_eq!(out[4], vec![]);
    assert_eq!(out[5], vec![cleared("herd", "dev")]);
}

#[test]
fn a_fleet_missing_from_the_tick_is_frozen_like_a_failed_one() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (
                0,
                vec![
                    ok("a", &[("dev", "blocked")]),
                    ok("b", &[("qa", "working")]),
                ],
            ),
            (500, vec![ok("b", &[("qa", "working")])]), // fleet a not listed at all
            (
                510,
                vec![
                    ok("a", &[("dev", "blocked")]),
                    ok("b", &[("qa", "working")]),
                ],
            ),
        ],
    );
    assert_eq!(out, vec![vec![blocked("a", "dev")], vec![], vec![]]);
}

#[test]
fn one_failed_fleet_does_not_stop_the_others() {
    let mut t = tracker();
    let out = t.tick(
        0,
        &[FleetReading::failed("a"), ok("b", &[("qa", "blocked")])],
    );
    assert_eq!(out, vec![blocked("b", "qa")]);
}

#[test]
fn an_unknown_status_freezes_the_agent_instead_of_clearing_it() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (0, vec![ok("herd", &[("dev", "blocked")])]),
            (100, vec![ok("herd", &[("dev", "unknown")])]),
            (200, vec![ok("herd", &[("dev", "")])]),
            (300, vec![ok("herd", &[("dev", "blocked")])]),
        ],
    );
    assert_eq!(
        out,
        vec![vec![blocked("herd", "dev")], vec![], vec![], vec![]]
    );
}

#[test]
fn an_unknown_status_does_not_start_an_alert() {
    let mut t = tracker();
    assert_eq!(t.tick(0, &[ok("herd", &[("dev", "unknown")])]), vec![]);
}

#[test]
fn already_blocked_agents_alert_once_on_the_first_snapshot_by_default() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (
                0,
                vec![ok(
                    "herd",
                    &[("dev", "blocked"), ("qa", "blocked"), ("pm", "idle")],
                )],
            ),
            (
                5,
                vec![ok(
                    "herd",
                    &[("dev", "blocked"), ("qa", "blocked"), ("pm", "idle")],
                )],
            ),
        ],
    );
    assert_eq!(
        out,
        vec![vec![blocked("herd", "dev"), blocked("herd", "qa")], vec![]]
    );
}

#[test]
fn already_blocked_agents_can_be_seeded_silently() {
    let mut t = AlertTracker::new(TrackerConfig {
        alert_existing: false,
        ..TrackerConfig::default()
    });
    let out = run(
        &mut t,
        &[
            (0, vec![ok("herd", &[("dev", "blocked")])]),
            (5, vec![ok("herd", &[("dev", "blocked")])]),
            (10, vec![ok("herd", &[("dev", "working")])]),
            (80, vec![ok("herd", &[("dev", "working")])]),
            (90, vec![ok("herd", &[("dev", "blocked")])]),
        ],
    );
    // Seeded silently, but it is still tracked: it clears, and a later block is a new alert.
    assert_eq!(
        out,
        vec![
            vec![],
            vec![],
            vec![],
            vec![cleared("herd", "dev")],
            vec![blocked("herd", "dev")]
        ]
    );
}

#[test]
fn first_snapshot_is_per_fleet_not_per_tracker() {
    let mut t = AlertTracker::new(TrackerConfig {
        alert_existing: false,
        ..TrackerConfig::default()
    });
    assert_eq!(
        t.tick(
            0,
            &[ok("a", &[("dev", "blocked")]), FleetReading::failed("b")]
        ),
        vec![]
    );
    // Fleet b is first read later: its already-blocked agent is seeded, not alerted; a's new block alerts.
    let out = t.tick(
        10,
        &[
            ok("a", &[("dev", "blocked"), ("qa", "blocked")]),
            ok("b", &[("x", "blocked")]),
        ],
    );
    assert_eq!(out, vec![blocked("a", "qa")]);
}

#[test]
fn restart_with_many_blocked_agents_alerts_each_exactly_once() {
    let mut t = tracker();
    let agents: Vec<(String, &str)> = (0..20).map(|i| (format!("agent{i}"), "blocked")).collect();
    let refs: Vec<(&str, &str)> = agents.iter().map(|(n, s)| (n.as_str(), *s)).collect();
    let first = t.tick(0, &[ok("herd", &refs)]);
    assert_eq!(first.len(), 20);
    for i in 1..5u64 {
        assert!(t.tick(i * 5 * S, &[ok("herd", &refs)]).is_empty());
    }
}

#[test]
fn fleets_and_agents_with_the_same_name_are_independent() {
    let mut t = tracker();
    let out = t.tick(
        0,
        &[
            ok("a", &[("dev", "blocked")]),
            ok("b", &[("dev", "working")]),
        ],
    );
    assert_eq!(out, vec![blocked("a", "dev")]);
    let out = t.tick(
        10,
        &[
            ok("a", &[("dev", "blocked")]),
            ok("b", &[("dev", "blocked")]),
        ],
    );
    assert_eq!(out, vec![blocked("b", "dev")]);
}

#[test]
fn duplicate_names_in_a_roster_count_as_blocked_if_any_is() {
    let mut t = tracker();
    let out = t.tick(0, &[ok("herd", &[("dev", "working"), ("dev", "blocked")])]);
    assert_eq!(out, vec![blocked("herd", "dev")]);
}

#[test]
fn status_is_compared_trimmed_and_case_insensitively_and_other_words_are_not_blocked() {
    let mut t = tracker();
    assert_eq!(
        t.tick(
            0,
            &[ok(
                "herd",
                &[
                    ("a", " Blocked "),
                    ("b", "BLOCKED"),
                    ("c", "unblocked"),
                    ("d", "done")
                ]
            )]
        ),
        vec![blocked("herd", "a"), blocked("herd", "b")]
    );
}

#[test]
fn a_clock_that_goes_backwards_does_not_clear_early() {
    let mut t = tracker();
    let out = run(
        &mut t,
        &[
            (100, vec![ok("herd", &[("dev", "blocked")])]),
            (110, vec![ok("herd", &[("dev", "working")])]),
            (50, vec![ok("herd", &[("dev", "working")])]),
        ],
    );
    assert_eq!(out, vec![vec![blocked("herd", "dev")], vec![], vec![]]);
}
