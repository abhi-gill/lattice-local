//! No command may read a secret back to the webview; redaction must stay wired.
use std::fs;
use std::path::PathBuf;

fn read(rel: &str) -> String {
    fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)).unwrap()
}

fn forbidden(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("secret_get") || n.contains("get_secret") || n.contains("token") || n.contains("read_secret")
}

#[test]
fn no_secret_getter() {
    for line in read("commands.list").lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        assert!(!forbidden(line), "forbidden command name in commands.list: {line}");
    }
    let lib = read("src/lib.rs");
    let start = lib.find("generate_handler![").unwrap() + "generate_handler![".len();
    let end = start + lib[start..].find(']').unwrap();
    for h in lib[start..end].split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let name = h.rsplit("::").next().unwrap();
        assert!(!forbidden(name), "forbidden handler name: {name}");
    }

    let src = read("src/commands/secrets.rs");
    let mut names = Vec::new();
    let mut rest = src.as_str();
    while let Some(i) = rest.find("#[tauri::command]") {
        rest = &rest[i + "#[tauri::command]".len()..];
        let f = rest.find("fn ").expect("fn after #[tauri::command]") + 3;
        let tail = &rest[f..];
        let e = tail.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap();
        names.push(tail[..e].to_string());
    }
    assert_eq!(names, vec!["secret_set", "secret_exists", "secret_delete"]);
}

#[test]
fn redaction_wired() {
    assert!(read("src/logging.rs").contains("RedactingMakeWriter"), "logging.rs must use RedactingMakeWriter");
}
