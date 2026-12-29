use fleet_alerts::{AlertKind, Request, SendError, Transport};
use ntfy_channels::*;
use std::cell::RefCell;

#[derive(Default)]
struct Fake(RefCell<Vec<Request>>);
impl Transport for Fake {
    fn send(&self, r: &Request) -> Result<(), SendError> {
        self.0.borrow_mut().push(r.clone());
        Ok(())
    }
}

fn all_on() -> Notifications {
    let mut n = Notifications::default()
        .with_server("https://ntfy.example.test", false)
        .unwrap();
    for id in ChannelId::ALL {
        let t = n.channels.get(id).topic.clone();
        n = n.with_channel(id, true, &t).unwrap();
    }
    n
}

fn blocked() -> Event {
    Event::Blocked {
        fleet: "herd".into(),
        agent: "dev".into(),
    }
}

#[test]
fn blocked_on_attention_is_the_lcc15_message_at_priority_4_on_the_attention_topic() {
    let f = Fake::default();
    assert_eq!(
        notify(&all_on(), ChannelId::Attention, &blocked(), None, &f),
        Ok(true)
    );
    let r = &f.0.borrow()[0];
    assert_eq!(r.url, "https://ntfy.example.test/lattice-attention");
    assert_eq!(r.header("Title"), Some("dev is blocked"));
    assert_eq!(r.header("Priority"), Some("4"));
    assert_eq!(r.header("Tags"), Some("warning"));
    assert!(r.body.ends_with("Fleet: herd"));
    assert!(r.header("Click").is_none() && r.header("Actions").is_none());
}

#[test]
fn cleared_on_status_is_priority_2_and_goes_to_the_configured_topic_not_a_hard_coded_one() {
    let n = all_on()
        .with_channel(ChannelId::Status, true, "quiet-one")
        .unwrap();
    let f = Fake::default();
    let ev = Event::Cleared {
        fleet: "herd".into(),
        agent: "dev".into(),
    };
    notify(&n, ChannelId::Status, &ev, None, &f).unwrap();
    let r = &f.0.borrow()[0];
    assert_eq!(r.url, "https://ntfy.example.test/quiet-one");
    assert_eq!(r.header("Title"), Some("dev is working again"));
    assert_eq!(r.header("Priority"), Some("2"));
    assert_eq!(r.header("Tags"), Some("white_check_mark"));
}

#[test]
fn it_matches_the_old_single_topic_request_for_the_same_alert() {
    use fleet_alerts::{build_request, Alert, AlertKind, NtfyConfig};
    let n = all_on();
    let alert = Alert {
        kind: AlertKind::Blocked,
        fleet: "herd".into(),
        agent: "dev".into(),
    };
    let old = build_request(
        &NtfyConfig::new("https://ntfy.example.test", "lattice-attention", true).unwrap(),
        &alert,
        Some("tok"),
    )
    .unwrap();
    let new = build(&n, ChannelId::Attention, &Event::from(&alert), Some("tok"))
        .unwrap()
        .unwrap();
    assert_eq!(old, new);
}

#[test]
fn a_disabled_channel_sends_nothing_but_a_test_always_goes_out_with_the_channel_named() {
    let n = Notifications::default()
        .with_server("https://ntfy.example.test", false)
        .unwrap();
    let f = Fake::default();
    assert_eq!(
        notify(&n, ChannelId::Review, &blocked(), None, &f),
        Ok(false)
    );
    assert!(f.0.borrow().is_empty());
    assert_eq!(
        notify(&n, ChannelId::Review, &Event::Test, None, &f),
        Ok(true)
    );
    let r = &f.0.borrow()[0];
    assert_eq!(r.url, "https://ntfy.example.test/lattice-review");
    assert_eq!(r.header("Title"), Some("Lattice test alert"));
    assert_eq!(r.header("Priority"), Some("3"));
    assert!(r.body.contains("review channel"));
}

#[test]
fn infra_is_2_on_success_and_4_on_failure_and_attention_failures_are_5() {
    let n = all_on();
    let ok = Event::Custom {
        title: "Backup finished".into(),
        lines: vec!["All good.".into()],
        ok: true,
    };
    let bad = Event::Custom {
        title: "Backup failed".into(),
        lines: vec!["Disk full.".into()],
        ok: false,
    };
    let p = |c, e: &Event| {
        build(&n, c, e, None)
            .unwrap()
            .unwrap()
            .header("Priority")
            .unwrap()
            .to_string()
    };
    assert_eq!(p(ChannelId::Infra, &ok), "2");
    assert_eq!(p(ChannelId::Infra, &bad), "4");
    assert_eq!(p(ChannelId::Attention, &bad), "5");
    assert_eq!(p(ChannelId::Review, &ok), "3");
    assert_eq!(p(ChannelId::Status, &ok), "2");
    let r = build(&n, ChannelId::Attention, &bad, None)
        .unwrap()
        .unwrap();
    assert_eq!(r.header("Tags"), Some("rotating_light"));
}

#[test]
fn custom_text_is_cleaned_and_limited_to_three_lines() {
    let n = all_on();
    let ev = Event::Custom {
        title: "Job\r\nInjected: x".into(),
        lines: vec!["a".into(), "b".into(), "c".into(), "d".into()],
        ok: true,
    };
    let r = build(&n, ChannelId::Status, &ev, None).unwrap().unwrap();
    assert!(!r.header("Title").unwrap().contains(['\r', '\n']));
    assert_eq!(r.body.lines().count(), 3);
}

#[test]
fn the_token_is_a_bearer_header_only_and_a_bad_one_or_no_server_is_an_error_naming_nothing() {
    let r = build(&all_on(), ChannelId::Attention, &blocked(), Some("tk_abc"))
        .unwrap()
        .unwrap();
    assert_eq!(r.header("Authorization"), Some("Bearer tk_abc"));
    assert_eq!(
        build(
            &all_on(),
            ChannelId::Attention,
            &blocked(),
            Some("bad token")
        ),
        Err(NotifyError::Token)
    );
    let none = Notifications::default();
    let e = build(&none, ChannelId::Attention, &blocked(), None).unwrap_err();
    assert_eq!(e, NotifyError::Config("save a server first".into()));
}

#[test]
fn a_transport_failure_is_reported_as_a_send_error() {
    struct Down;
    impl Transport for Down {
        fn send(&self, _: &Request) -> Result<(), SendError> {
            Err(SendError("HTTP 403".into()))
        }
    }
    assert_eq!(
        notify(&all_on(), ChannelId::Attention, &blocked(), None, &Down),
        Err(NotifyError::Send("HTTP 403".into()))
    );
}

#[test]
fn blocked_maps_to_attention_and_cleared_to_status() {
    assert_eq!(channel_for(AlertKind::Blocked), ChannelId::Attention);
    assert_eq!(channel_for(AlertKind::Cleared), ChannelId::Status);
}

#[test]
fn simulate_blocked_sends_a_blocked_to_attention_then_a_cleared_to_status_through_notify() {
    let f = Fake::default();
    let steps = simulate_blocked(
        &all_on(),
        "Lattice test",
        "TEST simulated agent",
        &|_| None,
        &f,
    );
    let channels: Vec<ChannelId> = steps.iter().map(|s| s.channel).collect();
    assert_eq!(channels, [ChannelId::Attention, ChannelId::Status]);
    assert!(steps.iter().all(|s| s.result == Ok(true)));
    let sent = f.0.borrow();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].url, "https://ntfy.example.test/lattice-attention");
    assert_eq!(
        sent[0].header("Title"),
        Some("TEST simulated agent is blocked")
    );
    assert_eq!(sent[0].header("Priority"), Some("4"));
    assert_eq!(sent[1].url, "https://ntfy.example.test/lattice-status");
    assert_eq!(
        sent[1].header("Title"),
        Some("TEST simulated agent is working again")
    );
    assert_eq!(sent[1].header("Priority"), Some("2"));
}

#[test]
fn simulate_blocked_with_the_status_channel_off_sends_one_message_and_reports_the_step_as_not_sent()
{
    let n = all_on()
        .with_channel(ChannelId::Status, false, "lattice-status")
        .unwrap();
    let f = Fake::default();
    let steps = simulate_blocked(&n, "Lattice test", "TEST simulated agent", &|_| None, &f);
    assert_eq!(steps[0].result, Ok(true));
    assert_eq!(steps[1].result, Ok(false));
    assert_eq!(f.0.borrow().len(), 1);
}

#[test]
fn simulate_blocked_asks_for_each_channels_own_token_and_sends_it_as_a_bearer_header_only() {
    use std::cell::RefCell;
    let asked = RefCell::new(Vec::new());
    let f = Fake::default();
    simulate_blocked(
        &all_on(),
        "Lattice test",
        "TEST simulated agent",
        &|c| {
            asked.borrow_mut().push(c);
            Some(format!("tok-{}", c.as_str()))
        },
        &f,
    );
    assert_eq!(*asked.borrow(), [ChannelId::Attention, ChannelId::Status]);
    let sent = f.0.borrow();
    assert_eq!(
        sent[0].header("Authorization"),
        Some("Bearer tok-attention")
    );
    assert_eq!(sent[1].header("Authorization"), Some("Bearer tok-status"));
}

#[test]
fn simulate_blocked_reports_a_failed_send_on_its_step_and_still_tries_the_next() {
    struct Down;
    impl Transport for Down {
        fn send(&self, _: &Request) -> Result<(), SendError> {
            Err(SendError("HTTP 403".into()))
        }
    }
    let steps = simulate_blocked(
        &all_on(),
        "Lattice test",
        "TEST simulated agent",
        &|_| None,
        &Down,
    );
    assert_eq!(steps[0].result, Err(NotifyError::Send("HTTP 403".into())));
    assert_eq!(steps[1].result, Err(NotifyError::Send("HTTP 403".into())));
}
