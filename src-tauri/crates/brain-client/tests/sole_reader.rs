//! Source assertion (D-03, D-09): credential reads happen only in auth.rs / oauth.rs.
//! A later accidental read elsewhere fails here before the node audit does.

use std::path::{Path, PathBuf};

/// The EXPLICIT credential-reader allowlist (D-03, D-09). A third reader must fail this guard,
/// never be added silently; `allowlist_is_exactly_auth_and_oauth` pins the contents.
const CREDENTIAL_READERS: [&str; 2] = ["auth.rs", "oauth.rs"];

const READ_PATTERNS: &[&str] = &[".get(&", "SecretStore::get", "store.get(", "ExposeSecret"];

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

fn code_lines(src: &str) -> impl Iterator<Item = &str> {
    src.lines().filter(|l| !l.trim_start().starts_with("//"))
}

#[test]
fn credential_reads_only_in_auth_and_oauth() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rs_files(&root, &mut files);
    assert!(files.iter().any(|f| f.ends_with("auth.rs")));
    let mut offenders = Vec::new();
    for f in &files {
        let name = f.file_name().unwrap().to_str().unwrap();
        let src = std::fs::read_to_string(f).unwrap();
        // Allowed readers. transport.rs may additionally use ExposeSecret ONLY, because the
        // bearer value handed over by auth.rs must be given to the rmcp transport config.
        let allowed_all = CREDENTIAL_READERS.contains(&name);
        for line in code_lines(&src) {
            for pat in READ_PATTERNS {
                if !line.contains(pat) {
                    continue;
                }
                let ok = allowed_all || (name == "transport.rs" && *pat == "ExposeSecret");
                if !ok {
                    offenders.push(format!("{name}: {pat}: {}", line.trim()));
                }
            }
        }
    }
    assert!(offenders.is_empty(), "credential read outside auth.rs/oauth.rs:\n{}", offenders.join("\n"));
}

#[test]
fn bearer_key_constructed_only_in_auth() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rs_files(&root, &mut files);
    for f in &files {
        let name = f.file_name().unwrap().to_str().unwrap();
        let src = std::fs::read_to_string(f).unwrap();
        let has_bearer_key = code_lines(&src).any(|l| l.contains("SecretKey::new(\"brain\""));
        assert!(!has_bearer_key || name == "auth.rs", "{name} builds a brain credential key");
    }
}

#[test]
fn allowlist_is_exactly_auth_and_oauth() {
    assert_eq!(CREDENTIAL_READERS, ["auth.rs", "oauth.rs"]);
    // Both allowed readers exist, so the allowlist cannot be satisfied vacuously.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for n in CREDENTIAL_READERS {
        assert!(root.join(n).is_file(), "{n} missing");
    }
}
