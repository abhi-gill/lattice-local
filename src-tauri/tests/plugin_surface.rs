//! Surface SHAPE of the `plugin_*` broker commands (05-04; D-04 register-once, D-05 token-only).
//!
//! Reads the source of `src/commands/plugins.rs` as text and asserts the SHAPE ONLY — never
//! runtime behavior. Later plans (05-05+) fill the command bodies; because this test checks
//! signatures, not `NotImplemented`, no later plan has to edit this file as the bodies land.
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

/// The D-04 register-once surface: exactly these ten commands, no more, no fewer.
const D04: [&str; 10] = [
    "plugin_list",
    "plugin_install",
    "plugin_activate",
    "plugin_deactivate",
    "plugin_grants_get",
    "plugin_grants_set",
    "plugin_fs",
    "plugin_data",
    "plugin_exec",
    "plugin_http",
];

/// The four brokers that carry effects: identity is the Rust-minted `token`, never a JS id (D-05).
const BROKERS: [&str; 4] = ["plugin_fs", "plugin_data", "plugin_exec", "plugin_http"];

/// Secret-shaped substrings that must never appear in a COMMAND name (a `token:` PARAM is fine).
const SECRET_SHAPED: [&str; 3] = ["token", "secret", "password"];

fn source() -> String {
    fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/commands/plugins.rs"))
        .expect("src/commands/plugins.rs must exist")
}

/// Every `#[tauri::command]` fn in the source as (name, params-text).
fn commands(src: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(i) = rest.find("#[tauri::command]") {
        rest = &rest[i + "#[tauri::command]".len()..];
        let f = match rest.find("fn ") {
            Some(x) => x + 3,
            None => break,
        };
        let after = &rest[f..];
        let ne = after.find(|c: char| !(c.is_alphanumeric() || c == '_')).expect("fn name end");
        let name = after[..ne].to_string();
        // Params between the first '(' and its matching ')'.
        let op = after.find('(').expect("param list open");
        let mut depth = 0usize;
        let mut end = op;
        for (k, c) in after[op..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = op + k;
                        break;
                    }
                }
                _ => {}
            }
        }
        out.push((name, after[op + 1..end].to_string()));
        rest = &after[end..];
    }
    out
}

/// Parameter names (leading `_` stripped, so `_token` reads as `token`).
fn param_names(params: &str) -> Vec<String> {
    params
        .split(',')
        .filter(|p| !p.trim().is_empty())
        .map(|p| p.split(':').next().unwrap_or("").trim().trim_start_matches('_').to_string())
        .collect()
}

#[test]
fn exactly_ten_tauri_commands() {
    assert_eq!(commands(&source()).len(), 10, "plugins.rs must declare exactly ten #[tauri::command] fns");
}

#[test]
fn surface_equals_the_d04_list() {
    let names: BTreeSet<String> = commands(&source()).into_iter().map(|(n, _)| n).collect();
    let expected: BTreeSet<String> = D04.iter().map(|s| s.to_string()).collect();
    let extra: Vec<_> = names.difference(&expected).collect();
    let missing: Vec<_> = expected.difference(&names).collect();
    assert!(extra.is_empty() && missing.is_empty(), "surface drift — extra: {extra:?}, missing: {missing:?}");
}

#[test]
fn no_command_name_is_secret_shaped() {
    for (name, _) in commands(&source()) {
        for bad in SECRET_SHAPED {
            assert!(!name.contains(bad), "command name `{name}` contains secret-shaped substring `{bad}` (D-05)");
        }
    }
}

#[test]
fn brokers_take_token_not_a_plugin_id() {
    let cmds = commands(&source());
    for broker in BROKERS {
        let (_, params) = cmds.iter().find(|(n, _)| n == broker).unwrap_or_else(|| panic!("missing broker {broker}"));
        let names = param_names(params);
        assert_eq!(names.first().map(String::as_str), Some("token"), "{broker} first param must be `token: String` (D-05)");
        assert!(params.contains("token: String"), "{broker} token param must be typed `String`");
        assert!(!names.iter().any(|p| p == "id" || p == "plugin_id"), "{broker} must NOT take a JS plugin id — identity is the token (D-05)");
    }
}
