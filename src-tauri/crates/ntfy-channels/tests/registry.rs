use ntfy_channels::*;

fn with_server() -> Notifications {
    Notifications::default()
        .with_server("https://ntfy.example.test/", false)
        .unwrap()
}

#[test]
fn defaults_are_four_off_channels_on_the_lattice_topics_with_the_brief_priorities() {
    let n = Notifications::default();
    let topics: Vec<_> = ChannelId::ALL
        .iter()
        .map(|c| n.channels.get(*c).topic.clone())
        .collect();
    assert_eq!(
        topics,
        [
            "lattice-attention",
            "lattice-review",
            "lattice-status",
            "lattice-infra"
        ]
    );
    assert!(ChannelId::ALL.iter().all(|c| !n.channels.get(*c).enabled));
    let prio: Vec<_> = ChannelId::ALL
        .iter()
        .map(|c| c.default_priority())
        .collect();
    assert_eq!(prio, [4, 3, 2, 2]);
    assert!(!n.any_enabled());
    assert_eq!(ChannelId::parse("review"), Some(ChannelId::Review));
    assert_eq!(ChannelId::parse("nope"), None);
}

#[test]
fn the_server_is_normalised_and_checked_and_a_channel_needs_a_server_to_be_on() {
    let n = with_server();
    assert_eq!(n.server, "https://ntfy.example.test");
    assert!(Notifications::default()
        .with_server("http://ntfy.example.test", false)
        .is_err());
    assert!(Notifications::default()
        .with_server("ftp://x", false)
        .is_err());
    assert!(Notifications::default()
        .with_channel(ChannelId::Status, true, "lattice-status")
        .is_err());
    let on = n
        .with_channel(ChannelId::Status, true, "my-status")
        .unwrap();
    assert!(on.any_enabled());
    assert_eq!(on.channels.status.topic, "my-status");
}

#[test]
fn a_bad_topic_is_refused_and_the_old_registry_is_untouched() {
    let n = with_server();
    for bad in ["", "bad topic", "a/b", &"x".repeat(65)] {
        assert!(
            n.with_channel(ChannelId::Review, true, bad).is_err(),
            "{bad}"
        );
    }
    assert_eq!(n.channels.review.topic, "lattice-review");
}

#[test]
fn clearing_the_server_is_only_allowed_with_every_channel_off() {
    let on = with_server()
        .with_channel(ChannelId::Attention, true, "a")
        .unwrap();
    assert!(on.with_server("", false).is_err());
    let off = with_server().with_server("", false).unwrap();
    assert_eq!(off.server, "");
}

#[test]
fn json_round_trips_and_a_minimal_hand_written_one_gets_defaults() {
    let n = with_server()
        .with_channel(ChannelId::Infra, true, "infra-x")
        .unwrap();
    let (back, src) = load(Some(&n.to_json()), None).unwrap();
    assert_eq!((back, src), (n, Source::Saved));
    let (min, _) = load(Some(r#"{"server":"https://ntfy.example.test"}"#), None).unwrap();
    assert_eq!(min.channels, Channels::default());
    assert_eq!(min.debounce_seconds, 60);
    assert!(load(Some("{nope"), None).is_err());
}

/// The migration of the single-topic config: the old topic becomes the attention topic, nothing is lost.
#[test]
fn the_old_single_topic_config_migrates_with_nothing_lost() {
    let old = r#"{"enabled":true,"server":"https://ntfy.example.test","topic":"my-alerts","debounceSeconds":120,"alertExisting":false,"allowPrivateNetwork":true}"#;
    let (n, src) = load(None, Some(old)).unwrap();
    assert_eq!(src, Source::Migrated);
    assert_eq!(n.server, "https://ntfy.example.test");
    assert_eq!(n.channels.attention.topic, "my-alerts");
    assert!(n.channels.attention.enabled);
    // cleared alerts used to share the one topic; they now go to status, so it is on too
    assert!(n.channels.status.enabled);
    // ... on a topic derived from the old (private) one, never the published default
    assert_eq!(n.channels.status.topic, "my-alerts-status");
    assert!(!n.channels.review.enabled && !n.channels.infra.enabled);
    assert_eq!(n.debounce_seconds, 120);
    assert!(!n.alert_existing);
    assert!(n.allow_private_network);
    assert!(n.validate().is_ok() && n.any_enabled());
}

#[test]
fn a_disabled_old_config_migrates_disabled_and_the_saved_key_wins_over_the_old_one() {
    let old = r#"{"enabled":false,"server":"https://ntfy.example.test","topic":"my-alerts"}"#;
    let (n, _) = load(None, Some(old)).unwrap();
    assert!(!n.channels.attention.enabled && !n.channels.status.enabled);
    assert_eq!(n.channels.attention.topic, "my-alerts");
    let (s, src) = load(Some(&Notifications::default().to_json()), Some(old)).unwrap();
    assert_eq!((s.server.as_str(), src), ("", Source::Saved));
    assert_eq!(
        load(None, None).unwrap(),
        (Notifications::default(), Source::Default)
    );
    // a blank old draft (nothing filled in) migrates to a blank registry
    let (blank, _) = load(None, Some(r#"{"enabled":false,"server":"","topic":""}"#)).unwrap();
    assert_eq!(blank, Notifications::default());
}

#[test]
fn the_derived_status_topic_stays_valid_and_within_64_characters() {
    let long = "a".repeat(64);
    let old =
        format!(r#"{{"enabled":true,"server":"https://ntfy.example.test","topic":"{long}"}}"#);
    let (n, _) = load(None, Some(&old)).unwrap();
    assert_eq!(n.channels.attention.topic, long);
    assert_eq!(n.channels.status.topic.len(), 64);
    assert!(n.channels.status.topic.ends_with("-status"));
    assert!(n.validate().is_ok());
}

#[test]
fn an_empty_old_topic_keeps_the_default_status_topic_and_a_bad_one_is_not_used_as_a_base() {
    let (n, _) = load(
        None,
        Some(r#"{"enabled":true,"server":"https://ntfy.example.test","topic":""}"#),
    )
    .unwrap();
    assert_eq!(n.channels.status.topic, "lattice-status");
    let (bad, _) = load(
        None,
        Some(r#"{"enabled":true,"server":"https://ntfy.example.test","topic":"a b"}"#),
    )
    .unwrap();
    assert_eq!(bad.channels.status.topic, "lattice-status");
    assert!(bad.validate().is_err());
}
