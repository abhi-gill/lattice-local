//! Shape assertion for the register-once sync/auth command surface (03-04, D-03).
//!
//! This is a TEST file, NOT a privilege/ACL file. It asserts the SURFACE SHAPE only — exact command
//! set, counts, no secret-shaped command names, and no secret return types. It is expected that a
//! later plan (03-16) edits the `NotImplemented`-shaped assumptions here as bodies fill in; doing so
//! does NOT widen the privilege boundary (the ACL files — commands.list, capabilities,
//! dist-isolation, generate_handler! — stay frozen after 03-04). Keep this file shape-only so body
//! plans touch it minimally.

use std::fs;
use std::path::PathBuf;

fn read(rel: &str) -> String {
    fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)).unwrap()
}

/// Extract every `#[tauri::command]` fn as `(name, signature)` where `signature` is the text from
/// `fn` up to the opening `{` (so it includes params and the return type).
fn commands(src: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(i) = rest.find("#[tauri::command]") {
        rest = &rest[i + "#[tauri::command]".len()..];
        let Some(f) = rest.find("fn ") else { break };
        let after = &rest[f + 3..];
        let paren = after.find('(').expect("command fn has no (");
        let brace = after.find('{').expect("command fn has no body");
        // A filled body may carry a generic runtime param (`fn cmd<R: Runtime>(...)`); the command
        // NAME is the identifier before the `<` or `(`, whichever comes first (03-16, W3). This keeps
        // the shape assertions (exact set, no secret-shaped name) intact as bodies land.
        let name_end = after[..paren].find('<').unwrap_or(paren);
        let name = after[..name_end].trim().to_string();
        out.push((name, after[..brace].to_string()));
        rest = &after[brace..];
    }
    out
}

/// The locked D-03 sync command set (12). Changing this list is a deliberate privilege change.
const SYNC: [&str; 12] = [
    "sync_status",
    "sync_provider_list",
    "sync_provider_set",
    "sync_provider_remove",
    "sync_start",
    "sync_pause",
    "sync_now",
    "sync_conflicts_list",
    "sync_e2e_enable",
    "sync_e2e_status",
    "sync_recover",
    "sync_device_enroll",
];

/// The locked D-03 auth command set (9).
const AUTH: [&str; 9] = [
    "auth_status",
    "auth_account_create",
    "auth_account_login",
    "auth_logout",
    "auth_preset_list",
    "auth_provider_set",
    "auth_provider_remove",
    "auth_oauth_begin",
    "auth_oauth_cancel",
];

/// A command NAME may never carry a secret-shaped substring; credentials are carried as PARAMS
/// (`password`/`passphrase`/`kit`/`code`), never named into the command (D-13, T-03-04-1).
const SECRET_SHAPED: [&str; 4] = ["token", "secret", "password", "passphrase"];

#[test]
fn sync_surface_is_exactly_the_locked_set() {
    let sync = commands(&read("src/commands/sync.rs"));
    let auth = commands(&read("src/commands/auth.rs"));

    assert_eq!(sync.len(), 12, "expected 12 sync_ commands, got {}", sync.len());
    assert_eq!(auth.len(), 9, "expected 9 auth_ commands, got {}", auth.len());

    let sync_names: Vec<&str> = sync.iter().map(|(n, _)| n.as_str()).collect();
    let auth_names: Vec<&str> = auth.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(sync_names, SYNC, "sync command set drifted from the D-03 list");
    assert_eq!(auth_names, AUTH, "auth command set drifted from the D-03 list");
}

#[test]
fn no_command_name_is_secret_shaped() {
    for (name, _) in commands(&read("src/commands/sync.rs")).iter().chain(commands(&read("src/commands/auth.rs")).iter()) {
        let lower = name.to_lowercase();
        for bad in SECRET_SHAPED {
            assert!(!lower.contains(bad), "command name `{name}` contains secret-shaped substring `{bad}`");
        }
    }
}

#[test]
fn credentials_are_carried_as_params_not_names() {
    // The sanctioned credential-bearing PARAMS are allowed (and expected) in the signatures: the
    // password crosses as a param on the account commands, and the recovery kit + passphrase as
    // params on sync_recover. This is exactly how a secret is carried WITHOUT a secret-shaped name.
    let auth = read("src/commands/auth.rs");
    assert!(auth.contains("password: String"), "auth account commands must take a `password` param");
    let sync = read("src/commands/sync.rs");
    assert!(sync.contains("kit: String") && sync.contains("passphrase: String"), "sync_recover must take `kit` + `passphrase` params");
}

#[test]
fn recovery_kit_is_the_only_secret_bearing_return_and_no_token_or_vdk_crosses() {
    let sync = commands(&read("src/commands/sync.rs"));
    let auth = commands(&read("src/commands/auth.rs"));

    // RecoveryKit is the single sanctioned exception (D-08): only sync_e2e_enable may return it.
    let kit_returners: Vec<&str> = sync
        .iter()
        .chain(auth.iter())
        .filter(|(_, sig)| sig.contains("RecoveryKit"))
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(kit_returners, ["sync_e2e_enable"], "RecoveryKit must be returned only by sync_e2e_enable");

    // No secret key / token material may ever be a command return type (D-05/D-13).
    for (name, sig) in sync.iter().chain(auth.iter()) {
        assert!(!sig.contains("TokenBundle"), "command `{name}` returns a TokenBundle (tokens are keychain-only, D-13)");
        assert!(!sig.contains("Vdk"), "command `{name}` returns a Vdk (key material never crosses to the webview, D-05)");
    }
}
