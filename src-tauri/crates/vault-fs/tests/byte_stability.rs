//! Byte-stability harness (D-06). One engine, shared by the production writer and the
//! deliberately lossy negative controls, so the harness is proven able to fail.
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use vault_fs::{atomic_write, read_note, write_note_verbatim, Eol, NoteRead, VaultError, VaultPath, VaultRoot};
use walkdir::WalkDir;

type Writer<'a> = &'a dyn Fn(&VaultRoot, &VaultPath, &NoteRead) -> Result<(), String>;

fn synthetic_src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/synthetic-vault")
}

fn sha(b: &[u8]) -> Vec<u8> {
    Sha256::digest(b).to_vec()
}

fn first_diff(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()))
}

fn copy_dir(src: &Path, dst: &Path) {
    for e in WalkDir::new(src).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file()) {
        let rel = e.path().strip_prefix(src).unwrap();
        let to = dst.join(rel);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(e.path(), to).unwrap();
    }
}

/// Independent eol/bom/final-newline scan (separate from vault_fs::detect_eol).
fn scan(bytes: &[u8]) -> (&'static str, bool, bool) {
    let (mut crlf, mut lone_cr, mut lone_lf) = (0, 0, 0);
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            if i > 0 && bytes[i - 1] == b'\r' {
                crlf += 1;
            } else {
                lone_lf += 1;
            }
        } else if b == b'\r' && bytes.get(i + 1) != Some(&b'\n') {
            lone_cr += 1;
        }
    }
    let kind = match (crlf, lone_cr, lone_lf) {
        (0, 0, _) => "lf",
        (_, 0, 0) => "crlf",
        (0, _, 0) => "cr",
        _ => "mixed",
    };
    (kind, bytes.starts_with(&[0xEF, 0xBB, 0xBF]), bytes.last() == Some(&b'\n'))
}

fn is_note(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()), Some("md" | "canvas" | "base"))
}

fn is_skipped(rel: &Path) -> bool {
    // .env* are never read; .git and volatile Obsidian workspace state are not notes.
    rel.components().any(|c| {
        let s = c.as_os_str().to_string_lossy();
        s == ".git" || s.starts_with(".env") || (s.starts_with("workspace") && s.ends_with(".json"))
    })
}

/// Runs the writer over every note under `root`. Err = first loss detected.
/// With show_names (synthetic corpus) NotText files are skipped; the real vault must have none.
fn engine(root_dir: &Path, writer: Writer, show_names: bool) -> Result<BTreeMap<String, usize>, String> {
    let root = VaultRoot::new(root_dir).map_err(|e| e.to_string())?;
    let mut counts = BTreeMap::new();
    for e in WalkDir::new(root.path()).sort_by_file_name().into_iter().filter_map(Result::ok) {
        if !e.file_type().is_file() {
            continue;
        }
        let rel_p = e.path().strip_prefix(root.path()).unwrap().to_path_buf();
        if is_skipped(&rel_p) || !is_note(&rel_p) {
            continue;
        }
        let label = if show_names { rel_p.display().to_string() } else { format!("<file#{}>", counts.values().sum::<usize>()) };
        let rel = VaultPath::parse(&rel_p.to_string_lossy()).map_err(|e| format!("{label}: {e}"))?;
        let before = fs::read(e.path()).map_err(|e| e.to_string())?;
        let note = match read_note(&root, &rel) {
            Ok(n) => n,
            Err(VaultError::NotText) if show_names => continue,
            Err(err) => return Err(format!("{label}: read failed: {err}")),
        };
        writer(&root, &rel, &note).map_err(|m| format!("{label}: writer: {m}"))?;
        let after = fs::read(e.path()).map_err(|e| e.to_string())?;
        if sha(&before) != sha(&after) {
            return Err(format!("{label}: bytes changed, first differing offset {}", first_diff(&before, &after)));
        }
        *counts.entry(rel_p.extension().unwrap().to_string_lossy().into_owned()).or_insert(0) += 1;
    }
    Ok(counts)
}

/// Production path only: no-op write must skip, then a forced atomic_write must reproduce bytes.
fn production(root: &VaultRoot, rel: &VaultPath, note: &NoteRead) -> Result<(), String> {
    let abs = root.resolve(rel).map_err(|e| e.to_string())?;
    let mtime = fs::metadata(&abs).and_then(|m| m.modified()).map_err(|e| e.to_string())?;
    let r = write_note_verbatim(root, rel, &note.text, &note.sha256).map_err(|e| e.to_string())?;
    if r.wrote {
        return Err("no-op write reported wrote=true".into());
    }
    let mtime2 = fs::metadata(&abs).and_then(|m| m.modified()).map_err(|e| e.to_string())?;
    if mtime != mtime2 {
        return Err("no-op write changed mtime".into());
    }
    atomic_write(&abs, note.text.as_bytes()).map_err(|e| e.to_string())
}

fn lossy(f: fn(&str, &Path) -> String) -> impl Fn(&VaultRoot, &VaultPath, &NoteRead) -> Result<(), String> {
    move |root, rel, note| {
        let abs = root.resolve(rel).map_err(|e| e.to_string())?;
        atomic_write(&abs, f(&note.text, rel.as_path()).as_bytes()).map_err(|e| e.to_string())
    }
}

fn synthetic_copy() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    copy_dir(&synthetic_src(), d.path());
    d
}

#[test]
fn synthetic_roundtrip() {
    let d = synthetic_copy();
    let counts = engine(d.path(), &production, true).unwrap_or_else(|m| panic!("{m}"));
    assert!(counts["md"] >= 10 && counts["canvas"] == 3 && counts["base"] == 1, "{counts:?}");
}

#[test]
fn eol_bom_independent() {
    let d = synthetic_copy();
    let root = VaultRoot::new(d.path()).unwrap();
    let mut seen = 0;
    for e in WalkDir::new(root.path()).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file()) {
        let rel_s = e.path().strip_prefix(root.path()).unwrap().to_string_lossy().into_owned();
        let Ok(n) = read_note(&root, &VaultPath::parse(&rel_s).unwrap()) else { continue };
        let bytes = fs::read(e.path()).unwrap();
        let (kind, bom, fnl) = scan(&bytes);
        let k = match n.eol {
            Eol::Lf => "lf",
            Eol::Crlf => "crlf",
            Eol::Cr => "cr",
            Eol::Mixed => "mixed",
        };
        assert_eq!((k, n.bom, n.final_newline), (kind, bom, fnl), "{rel_s}");
        match rel_s.as_str() {
            "mixed-eol.md" => assert_eq!(k, "mixed"),
            "cr-only.md" => assert_eq!(k, "cr"),
            "crlf.md" => assert_eq!(k, "crlf"),
            "bom.md" => assert!(n.bom),
            _ => {}
        }
        seen += 1;
    }
    assert!(seen >= 15);
}

#[test]
fn invalid_utf8_refused() {
    let d = synthetic_copy();
    let root = VaultRoot::new(d.path()).unwrap();
    let p = d.path().join("invalid-utf8.md");
    let before = fs::read(&p).unwrap();
    let r = read_note(&root, &VaultPath::parse("invalid-utf8.md").unwrap());
    assert!(matches!(r, Err(VaultError::NotText)));
    assert_eq!(fs::read(&p).unwrap(), before);
}

#[test]
fn negative_controls() {
    // Sanity: production passes the same corpus.
    assert!(engine(synthetic_copy().path(), &production, true).is_ok());
    let crlf_to_lf = lossy(|t, _| t.replace("\r\n", "\n"));
    let strip_final_nl = lossy(|t, _| t.strip_suffix('\n').unwrap_or(t).to_string());
    let pretty_json = lossy(|t, p| {
        if p.extension().is_some_and(|e| e == "canvas") {
            let v: serde_json::Value = serde_json::from_str(t).unwrap();
            serde_json::to_string_pretty(&v).unwrap()
        } else {
            t.to_string()
        }
    });
    let strip_bom = lossy(|t, _| t.strip_prefix('\u{FEFF}').unwrap_or(t).to_string());
    let controls: [(&str, Writer); 4] = [
        ("crlf->lf", &crlf_to_lf),
        ("strip final newline", &strip_final_nl),
        ("json re-serialize", &pretty_json),
        ("strip bom", &strip_bom),
    ];
    for (name, w) in controls {
        let d = synthetic_copy();
        assert!(engine(d.path(), w, true).is_err(), "lossy writer '{name}' was NOT detected by the harness");
    }
}

#[test]
fn real_vault_roundtrip() {
    let Ok(dir) = std::env::var("LATTICE_FIXTURE_VAULT") else {
        println!("partial: real vault skipped (LATTICE_FIXTURE_VAULT unset)");
        return;
    };
    let counts = engine(Path::new(&dir), &production, false).unwrap_or_else(|m| panic!("{m}"));
    println!("real vault note counts: {counts:?}");
    assert!(counts.get("md").copied().unwrap_or(0) > 0, "zero .md files found in fixture vault");
    let st = std::process::Command::new("git")
        .args(["-C", &dir, "status", "--porcelain"])
        .output()
        .unwrap();
    assert!(st.status.success());
    assert!(st.stdout.is_empty(), "round trip dirtied the fixture clone");
}
