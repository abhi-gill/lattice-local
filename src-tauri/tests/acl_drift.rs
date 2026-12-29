//! ACL drift: generate_handler! == commands.list == capability allow-* permissions.
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

fn manifest(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

/// Extract handler names from the single `generate_handler![...]` invocation,
/// stripping any `a::b::` path prefixes.
fn handler_names(lib_rs: &str) -> BTreeSet<String> {
    let start = lib_rs
        .find("generate_handler![")
        .expect("generate_handler! invocation not found")
        + "generate_handler![".len();
    let end = start + lib_rs[start..].find(']').expect("unterminated generate_handler!");
    lib_rs[start..end]
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.rsplit("::").next().unwrap().to_string())
        .collect()
}

fn commands_list(text: &str) -> BTreeSet<String> {
    text.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

/// allow-* permission identifiers from a capability JSON (string entries only).
fn allow_perms(cap_json: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = cap_json;
    while let Some(i) = rest.find("\"allow-") {
        let s = &rest[i + 1..];
        let e = s.find('"').expect("unterminated string");
        out.insert(s[..e].to_string());
        rest = &s[e + 1..];
    }
    out
}

fn diff(a: &BTreeSet<String>, b: &BTreeSet<String>) -> Vec<String> {
    a.symmetric_difference(b).cloned().collect()
}

#[test]
fn acl_drift() {
    let lib = fs::read_to_string(manifest("src/lib.rs")).unwrap();
    let list = commands_list(&fs::read_to_string(manifest("commands.list")).unwrap());
    let handlers = handler_names(&lib);
    assert!(diff(&handlers, &list).is_empty(), "handler vs commands.list drift: {:?}", diff(&handlers, &list));

    let perms = allow_perms(&fs::read_to_string(manifest("capabilities/main.json")).unwrap());
    let expected: BTreeSet<String> = list.iter().map(|c| format!("allow-{}", c.replace('_', "-"))).collect();
    assert!(diff(&perms, &expected).is_empty(), "capability vs commands.list drift: {:?}", diff(&perms, &expected));
}

#[test]
fn acl_drift_detects() {
    let synthetic = "tauri::generate_handler![\n a::app_info,\n commands::x::extra_cmd,\n]";
    let handlers = handler_names(synthetic);
    let list: BTreeSet<String> = ["app_info".to_string()].into();
    assert_eq!(diff(&handlers, &list), vec!["extra_cmd".to_string()]);

    let perms = allow_perms(r#"{"permissions":["allow-app-info","allow-ghost"]}"#);
    let expected: BTreeSet<String> = ["allow-app-info".to_string()].into();
    assert_eq!(diff(&perms, &expected), vec!["allow-ghost".to_string()]);
}
