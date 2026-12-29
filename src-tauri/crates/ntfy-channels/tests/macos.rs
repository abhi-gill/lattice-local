use ntfy_channels::macos::*;
use ntfy_channels::*;
use std::fs;

fn all_on() -> Notifications {
    let mut n = Notifications::default()
        .with_server("https://ntfy.example.test/", false)
        .unwrap();
    for id in ChannelId::ALL {
        let t = n.channels.get(id).topic.clone();
        n = n.with_channel(id, true, &t).unwrap();
    }
    n
}

#[test]
fn the_generated_config_is_exactly_this() {
    let text = generate(&all_on()).unwrap();
    let body = text
        .split_once("\nservers:")
        .map(|(_, b)| format!("servers:{b}"))
        .unwrap();
    assert_eq!(
        body,
        "servers:\n  - url: \"https://ntfy.example.test\"\n    topics:\n      - name: \"lattice-attention\"\n        icon_symbol: exclamationmark.triangle.fill\n        silent: false\n      - name: \"lattice-review\"\n        icon_symbol: checklist\n      - name: \"lattice-status\"\n        silent: true\n      - name: \"lattice-infra\"\n        silent: true\n"
    );
}

#[test]
fn it_has_no_token_no_actions_and_no_scripts_and_says_where_the_token_goes() {
    let text = generate(&all_on()).unwrap();
    for banned in [
        "token:",
        "actions",
        "auto_run_script",
        "script",
        "click_url",
        "Bearer",
    ] {
        // the header comment may name the keychain command; no key of that name may exist
        let keys: Vec<_> = text
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .collect();
        assert!(!keys.iter().any(|l| l.contains(banned)), "{banned}");
    }
    assert!(text.contains("ntfy-macos auth add"));
    assert!(text.lines().next().unwrap().starts_with('#'));
}

#[test]
fn only_enabled_channels_get_a_topic_and_custom_topics_are_used() {
    let n = all_on()
        .with_channel(ChannelId::Review, false, "lattice-review")
        .unwrap()
        .with_channel(ChannelId::Attention, true, "my-attention")
        .unwrap();
    let t = generate(&n).unwrap();
    assert!(t.contains("name: \"my-attention\""));
    assert!(!t.contains("lattice-review"));
}

#[test]
fn it_refuses_without_a_server_or_without_an_enabled_channel() {
    assert!(generate(&Notifications::default()).is_err());
    let n = Notifications::default()
        .with_server("https://ntfy.example.test", false)
        .unwrap();
    assert_eq!(
        generate(&n).unwrap_err(),
        "turn on at least one channel first"
    );
}

#[test]
fn write_keeps_exactly_one_backup_of_the_previous_file_and_replaces_hand_edits() {
    let home = tempfile::tempdir().unwrap();
    let path = config_path(home.path());
    assert!(path.ends_with(".config/ntfy-macos/config.yml"));
    assert!(!write_config(&path, "first\n").unwrap());
    let bak = path.with_file_name("config.yml.bak");
    assert!(!bak.exists());
    assert!(write_config(&path, "second\n").unwrap());
    assert_eq!(fs::read_to_string(&bak).unwrap(), "first\n");
    fs::write(&path, "hand edit\n").unwrap();
    assert!(write_config(&path, "third\n").unwrap());
    assert_eq!(fs::read_to_string(&path).unwrap(), "third\n");
    assert_eq!(fs::read_to_string(&bak).unwrap(), "hand edit\n");
    let names: Vec<_> = fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
}

#[test]
fn status_reports_config_backup_app_and_whether_it_runs() {
    let home = tempfile::tempdir().unwrap();
    let apps = tempfile::tempdir().unwrap();
    let s = status(home.path(), apps.path(), &|| true, None);
    assert!(s.supported && !s.config_exists && !s.backup_exists && !s.app_installed);
    assert!(!s.running, "not asked, and not true, without the app");
    let path = config_path(home.path());
    write_config(&path, "a").unwrap();
    write_config(&path, "b").unwrap();
    fs::create_dir(apps.path().join("ntfy-macos.app")).unwrap();
    let s = status(home.path(), apps.path(), &|| true, None);
    assert!(s.config_exists && s.backup_exists && s.app_installed && s.running);
    assert!(!status(home.path(), apps.path(), &|| false, None).running);
    assert!(s.config_path.ends_with("ntfy-macos/config.yml"));
    let json = serde_json::to_string(&s).unwrap();
    assert!(json.contains("\"configPath\"") && json.contains("\"appInstalled\""));
    assert!(!unsupported().supported);
}

#[test]
fn status_carries_the_token_presence_the_caller_found_and_nothing_when_not_asked() {
    let home = tempfile::tempdir().unwrap();
    let apps = tempfile::tempdir().unwrap();
    let asked = status(home.path(), apps.path(), &|| false, Some(false));
    assert_eq!(asked.credential_present, Some(false));
    assert!(serde_json::to_string(&asked)
        .unwrap()
        .contains("\"credentialPresent\":false"));
    assert_eq!(
        status(home.path(), apps.path(), &|| false, None).credential_present,
        None
    );
    assert_eq!(unsupported().credential_present, None);
}

#[test]
fn the_presence_query_names_the_service_and_the_server_and_never_asks_for_the_secret() {
    let args = presence_args("https://ntfy.example.test");
    assert_eq!(
        args,
        [
            "find-generic-password",
            "-s",
            "com.ntfy-macos.auth",
            "-a",
            "https://ntfy.example.test"
        ]
    );
    assert_eq!(KEYCHAIN_SERVICE, "com.ntfy-macos.auth");
    // -w prints the password and -g prints it to stderr: neither may ever be part of this query.
    assert!(!args.iter().any(|a| a == "-w" || a == "-g"), "{args:?}");
}

#[cfg(unix)]
#[test]
fn a_symlinked_config_is_refused_and_left_alone() {
    let home = tempfile::tempdir().unwrap();
    let path = config_path(home.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let target = home.path().join("dotfiles-config.yml");
    fs::write(&target, "mine\n").unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(write_config(&path, "new\n").is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), "mine\n");
    assert!(fs::symlink_metadata(&path)
        .unwrap()
        .file_type()
        .is_symlink());
}
