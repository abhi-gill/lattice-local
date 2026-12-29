//! Curated manifest integrity (D-12): the four pins are present and well-formed, and `verify_bytes`
//! fails closed on a wrong hash.

use plugin_host::{curated_set, verify_bytes, PluginError};

#[test]
fn four_curated_plugins_with_64_hex_pins() {
    let set = curated_set();
    assert_eq!(set.len(), 4, "D-12 curated set is exactly four plugins");
    for p in &set {
        assert_eq!(p.sha256_main.len(), 64, "{} main pin must be 64 hex chars", p.id);
        assert!(
            p.sha256_main.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "{} main pin must be lowercase hex",
            p.id
        );
    }
}

#[test]
fn curated_ids_are_the_locked_four() {
    let ids: Vec<&str> = curated_set().iter().map(|p| p.id).collect();
    for want in ["data-files-editor", "project-manager", "obsidian-git", "obsidian-icon-folder"] {
        assert!(ids.contains(&want), "missing curated id {want}");
    }
}

#[test]
fn wrong_hash_rejected() {
    // Pin for one plugin, bytes that cannot hash to it => fail closed (D-12).
    let pin = curated_set()[0].sha256_main;
    assert!(matches!(verify_bytes(b"tampered bytes", pin), Err(PluginError::HashMismatch)));
}

#[test]
fn verify_round_trips_on_known_vector() {
    // sha256("") — independent of any confidential artifact.
    let empty_pin = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    assert!(verify_bytes(b"", empty_pin).is_ok());
    assert!(verify_bytes(b"not empty", empty_pin).is_err());
}
