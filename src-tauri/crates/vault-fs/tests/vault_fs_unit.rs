use std::fs;
use vault_fs::*;

fn setup() -> (tempfile::TempDir, VaultRoot) {
    let d = tempfile::tempdir().unwrap();
    let r = VaultRoot::new(d.path()).unwrap();
    (d, r)
}

fn vp(s: &str) -> VaultPath {
    VaultPath::parse(s).unwrap()
}

#[test]
fn scoping_rejects_escapes() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("file.txt");
    fs::write(&f, "x").unwrap();
    assert!(VaultRoot::new(&f).is_err());
    for bad in ["/abs", "../x", "a/../../x", "", "a\0b", "C:\\x", "a\\..\\b"] {
        assert!(matches!(VaultPath::parse(bad), Err(VaultError::PathEscape)), "{bad}");
    }
    let (d, r) = setup();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret.md"), "s").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.path(), d.path().join("link")).unwrap();
        assert!(matches!(r.resolve(&vp("link/secret.md")), Err(VaultError::PathEscape)));
        assert!(matches!(read_note(&r, &vp("link/secret.md")), Err(VaultError::PathEscape)));
    }
}

#[test]
fn read_metadata() {
    let (d, r) = setup();
    let cases: Vec<(&[u8], Eol, bool, bool)> = vec![
        (b"a\r\nb\r\n", Eol::Crlf, false, true),
        (b"\xEF\xBB\xBFhi", Eol::Lf, true, false),
        (b"a\nb\r\n", Eol::Mixed, false, true),
        (b"a\rb", Eol::Cr, false, false),
        (b"abc", Eol::Lf, false, false),
        (b"", Eol::Lf, false, false),
    ];
    for (bytes, eol, bom, fnl) in cases {
        fs::write(d.path().join("n.md"), bytes).unwrap();
        let n = read_note(&r, &vp("n.md")).unwrap();
        assert_eq!(n.text.as_bytes(), bytes);
        assert_eq!(n.eol, eol, "{bytes:?}");
        assert_eq!(n.bom, bom);
        assert_eq!(n.final_newline, fnl);
    }
    fs::write(d.path().join("n.md"), b"\xEF\xBB\xBFhi").unwrap();
    assert!(read_note(&r, &vp("n.md")).unwrap().text.starts_with('\u{FEFF}'));
}

#[test]
fn invalid_utf8_refused() {
    let (d, r) = setup();
    fs::write(d.path().join("b.md"), [0xFF, 0xFE, 0x00]).unwrap();
    assert!(matches!(read_note(&r, &vp("b.md")), Err(VaultError::NotText)));
}

#[test]
fn identical_write_is_noop() {
    let (d, r) = setup();
    let p = d.path().join("n.md");
    fs::write(&p, "same\r\n").unwrap();
    let old = filetime::FileTime::from_unix_time(1_000_000_000, 0);
    filetime::set_file_mtime(&p, old).unwrap();
    let n = read_note(&r, &vp("n.md")).unwrap();
    let w = write_note_verbatim(&r, &vp("n.md"), "same\r\n", &n.sha256).unwrap();
    assert!(!w.wrote);
    let m = filetime::FileTime::from_last_modification_time(&fs::metadata(&p).unwrap());
    assert_eq!(m, old);
}

#[test]
fn stale_base_conflicts() {
    let (d, r) = setup();
    let p = d.path().join("n.md");
    fs::write(&p, "disk").unwrap();
    let err = write_note_verbatim(&r, &vp("n.md"), "new", "deadbeef").unwrap_err();
    match err {
        VaultError::Conflict { current_hash } => {
            assert_eq!(current_hash, read_note(&r, &vp("n.md")).unwrap().sha256)
        }
        e => panic!("{e:?}"),
    }
    assert_eq!(fs::read(&p).unwrap(), b"disk");
}

#[test]
fn write_exact_bytes_perms_no_temp() {
    let (d, r) = setup();
    let p = d.path().join("n.md");
    fs::write(&p, "old").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&p, fs::Permissions::from_mode(0o640)).unwrap();
    }
    let n = read_note(&r, &vp("n.md")).unwrap();
    let text = "\u{FEFF}a\r\nb\r\nc";
    let w = write_note_verbatim(&r, &vp("n.md"), text, &n.sha256).unwrap();
    assert!(w.wrote);
    assert_eq!(fs::read(&p).unwrap(), text.as_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o640);
    }
    let temps = |d: &std::path::Path| {
        fs::read_dir(d).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with(TEMP_PREFIX)).count()
    };
    assert_eq!(temps(d.path()), 0);
    // forced error: target is a directory, rename must fail and temp must be cleaned
    fs::create_dir(d.path().join("dir")).unwrap();
    assert!(atomic_write(&d.path().join("dir"), b"x").is_err());
    assert_eq!(temps(d.path()), 0);
}

#[test]
fn list_and_sweep() {
    let (d, r) = setup();
    for (p, c) in [("a.md", "x"), ("sub/b.canvas", "{}"), ("c.base", ""), ("img.png", ""), (".lattice-tmp-zzz", "t"), (".git/config", ""), (".env", "S"), (".env.local", "S")] {
        let f = d.path().join(p);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, c).unwrap();
    }
    let mut l = list(&r).unwrap();
    l.sort_by(|a, b| a.path.cmp(&b.path));
    let got: Vec<(String, EntryKind)> = l.into_iter().map(|e| (e.path, e.kind)).collect();
    assert_eq!(
        got,
        vec![
            ("a.md".into(), EntryKind::Md),
            ("c.base".into(), EntryKind::Base),
            ("img.png".into(), EntryKind::Other),
            ("sub/b.canvas".into(), EntryKind::Canvas),
        ]
    );
    assert_eq!(sweep_temp_files(&r).unwrap(), 1);
    assert!(!d.path().join(".lattice-tmp-zzz").exists());
}
