use std::fs;
use tempfile::TempDir;
use vault_fs::*;

fn vault() -> (TempDir, VaultRoot) {
    let d = tempfile::tempdir().unwrap();
    let r = VaultRoot::new(d.path()).unwrap();
    (d, r)
}
fn vp(s: &str) -> VaultPath {
    VaultPath::parse(s).unwrap()
}

mod deny {
    use super::*;

    fn denied_read(rel: &str, setup: &str) {
        let (d, r) = vault();
        let p = d.path().join(setup);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, "SECRET").unwrap();
        assert!(matches!(read_note(&r, &vp(rel)), Err(VaultError::Denied)), "{rel}");
    }

    #[test]
    fn env() {
        denied_read(".env", ".env");
    }
    #[test]
    fn env_local_nested() {
        denied_read("sub/.env.local", "sub/.env.local");
    }
    #[test]
    fn uppercase() {
        denied_read(".ENV", ".env");
    }
    #[test]
    fn git() {
        denied_read(".git/config", ".git/config");
        denied_read(".GIT/HEAD", ".git/HEAD");
    }
    #[test]
    fn temp_prefix() {
        denied_read(".lattice-tmp-abc", ".lattice-tmp-abc");
    }
    #[cfg(unix)]
    #[test]
    fn symlink_to_env() {
        let (d, r) = vault();
        fs::write(d.path().join(".env"), "SECRET").unwrap();
        std::os::unix::fs::symlink(d.path().join(".env"), d.path().join("link.md")).unwrap();
        assert!(matches!(read_note(&r, &vp("link.md")), Err(VaultError::Denied)));
        assert!(matches!(write_note_verbatim(&r, &vp("link.md"), "x", "h"), Err(VaultError::Denied)));
    }
    #[test]
    fn write_denied_in_obsidian_read_allowed() {
        let (d, r) = vault();
        fs::create_dir(d.path().join(".obsidian")).unwrap();
        fs::write(d.path().join(".obsidian/app.json"), "{}").unwrap();
        let n = read_note(&r, &vp(".obsidian/app.json")).unwrap();
        assert!(matches!(write_note_verbatim(&r, &vp(".obsidian/app.json"), "{ }", &n.sha256), Err(VaultError::Denied)));
    }
    #[test]
    fn normal_paths_work() {
        let (d, r) = vault();
        fs::create_dir(d.path().join("notes")).unwrap();
        fs::write(d.path().join("notes/a.md"), "hi").unwrap();
        assert_eq!(read_note(&r, &vp("notes/a.md")).unwrap().text, "hi");
    }
}

mod tree {
    use super::*;

    #[test]
    fn ordering_folders_first_case_insensitive() {
        let (d, r) = vault();
        fs::create_dir(d.path().join("Zdir")).unwrap();
        fs::create_dir(d.path().join("adir")).unwrap();
        fs::write(d.path().join("adir/x.md"), "x").unwrap();
        fs::write(d.path().join("b.md"), "b").unwrap();
        fs::write(d.path().join("A.md"), "a").unwrap();
        let paths: Vec<_> = tree(&r).unwrap().into_iter().map(|e| e.path).collect();
        assert_eq!(paths, ["adir", "adir/x.md", "Zdir", "A.md", "b.md"]);
    }
    #[test]
    fn hides_dot_folders() {
        let (d, r) = vault();
        for f in [".obsidian", ".trash", ".git", ".claude"] {
            fs::create_dir(d.path().join(f)).unwrap();
            fs::write(d.path().join(f).join("f.md"), "x").unwrap();
        }
        fs::write(d.path().join("n.md"), "x").unwrap();
        let paths: Vec<_> = tree(&r).unwrap().into_iter().map(|e| e.path).collect();
        assert_eq!(paths, ["n.md"]);
    }
    #[test]
    fn hides_denied_and_temp() {
        let (d, r) = vault();
        fs::write(d.path().join(".env"), "s").unwrap();
        fs::write(d.path().join(".lattice-tmp-x"), "s").unwrap();
        fs::write(d.path().join("ok.md"), "s").unwrap();
        assert_eq!(tree(&r).unwrap().len(), 1);
    }
    #[test]
    fn stat_fields_and_json_keys() {
        let (d, r) = vault();
        let f = d.path().join("n.md");
        fs::write(&f, "hello").unwrap();
        filetime::set_file_mtime(&f, filetime::FileTime::from_unix_time(1_700_000_000, 0)).unwrap();
        fs::create_dir(d.path().join("dir")).unwrap();
        let t = tree(&r).unwrap();
        let file = t.iter().find(|e| e.path == "n.md").unwrap();
        assert_eq!((file.size, file.mtime_ms, file.is_dir, file.kind), (5, 1_700_000_000_000, false, EntryKind::Md));
        let dir = t.iter().find(|e| e.path == "dir").unwrap();
        assert!(dir.is_dir && dir.size == 0 && dir.kind == EntryKind::Other);
        let j = serde_json::to_string(file).unwrap();
        assert!(j.contains("\"isDir\"") && j.contains("\"mtimeMs\""));
    }
    #[cfg(unix)]
    #[test]
    fn symlinks_skipped() {
        let (d, r) = vault();
        fs::write(d.path().join("real.md"), "x").unwrap();
        std::os::unix::fs::symlink(d.path().join("real.md"), d.path().join("l.md")).unwrap();
        assert_eq!(tree(&r).unwrap().len(), 1);
    }
}

mod write_log {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn match_within_ttl() {
        let w = WriteLog::new();
        let t = Instant::now();
        w.record_at("a.md", "h1", t);
        assert!(w.matches_at("a.md", "h1", t + Duration::from_secs(1)));
        assert!(w.matches_at("a.md", "h1", t + Duration::from_secs(2)), "not consumed");
    }
    #[test]
    fn mismatch() {
        let w = WriteLog::new();
        w.record("a.md", "h1");
        assert!(!w.matches("a.md", "h2"));
        assert!(!w.matches("b.md", "h1"));
        assert!(w.matches("a.md", "h1"));
    }
    #[test]
    fn expiry() {
        let w = WriteLog::new();
        let t = Instant::now();
        w.record_at("a.md", "h1", t);
        assert!(!w.matches_at("a.md", "h1", t + Duration::from_secs(6)));
    }
}

mod ops {
    use super::*;

    #[test]
    fn create_new_ok() {
        let (d, r) = vault();
        create_note(&r, &vp("a.md"), "hi").unwrap();
        assert_eq!(fs::read_to_string(d.path().join("a.md")).unwrap(), "hi");
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1, "no temp left");
    }
    #[test]
    fn create_existing_not_clobbered() {
        let (d, r) = vault();
        fs::write(d.path().join("a.md"), "orig").unwrap();
        assert!(matches!(create_note(&r, &vp("a.md"), "new"), Err(VaultError::Exists)));
        assert_eq!(fs::read_to_string(d.path().join("a.md")).unwrap(), "orig");
    }
    #[test]
    fn create_traversal_and_env() {
        let (_d, r) = vault();
        assert!(matches!(VaultPath::parse("../x.md"), Err(VaultError::PathEscape)));
        assert!(matches!(create_note(&r, &vp(".env"), "x"), Err(VaultError::Denied)));
        assert!(create_note(&r, &vp("nodir/x.md"), "x").is_err());
    }
    #[test]
    fn mkdir_ok_and_exists() {
        let (d, r) = vault();
        create_dir(&r, &vp("sub")).unwrap();
        assert!(d.path().join("sub").is_dir());
        assert!(matches!(create_dir(&r, &vp("sub")), Err(VaultError::Exists)));
        assert!(matches!(create_dir(&r, &vp(".git")), Err(VaultError::Denied)));
    }
    #[test]
    fn rename_ok() {
        let (d, r) = vault();
        fs::write(d.path().join("a.md"), "x").unwrap();
        rename_entry(&r, &vp("a.md"), &vp("b.md")).unwrap();
        assert!(!d.path().join("a.md").exists());
        assert_eq!(fs::read_to_string(d.path().join("b.md")).unwrap(), "x");
    }
    #[test]
    fn rename_dir_ok() {
        let (d, r) = vault();
        fs::create_dir(d.path().join("d1")).unwrap();
        fs::write(d.path().join("d1/n.md"), "x").unwrap();
        rename_entry(&r, &vp("d1"), &vp("d2")).unwrap();
        assert!(d.path().join("d2/n.md").exists() && !d.path().join("d1").exists());
    }
    #[test]
    fn rename_onto_existing() {
        let (d, r) = vault();
        fs::write(d.path().join("a.md"), "A").unwrap();
        fs::write(d.path().join("b.md"), "B").unwrap();
        assert!(matches!(rename_entry(&r, &vp("a.md"), &vp("b.md")), Err(VaultError::Exists)));
        assert_eq!(fs::read_to_string(d.path().join("a.md")).unwrap(), "A");
        assert_eq!(fs::read_to_string(d.path().join("b.md")).unwrap(), "B");
    }
    #[test]
    fn rename_into_git_denied() {
        let (d, r) = vault();
        fs::create_dir(d.path().join(".git")).unwrap();
        fs::write(d.path().join("a.md"), "A").unwrap();
        assert!(matches!(rename_entry(&r, &vp("a.md"), &vp(".git/x")), Err(VaultError::Denied)));
    }
    #[test]
    fn rename_from_env_denied() {
        let (d, r) = vault();
        fs::write(d.path().join(".env"), "S").unwrap();
        assert!(matches!(rename_entry(&r, &vp(".env"), &vp("pub.md")), Err(VaultError::Denied)));
    }
    #[test]
    fn trash_moves_with_same_bytes() {
        let (d, r) = vault();
        let td = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a.md"), b"bytes\r\n").unwrap();
        trash_entry(&r, &vp("a.md"), &DirTrasher::new(td.path())).unwrap();
        assert!(!d.path().join("a.md").exists());
        assert_eq!(fs::read(td.path().join("a.md")).unwrap(), b"bytes\r\n");
    }
    #[test]
    fn trash_denied_and_missing() {
        let (d, r) = vault();
        let td = tempfile::tempdir().unwrap();
        fs::write(d.path().join(".env"), "S").unwrap();
        assert!(matches!(trash_entry(&r, &vp(".env"), &DirTrasher::new(td.path())), Err(VaultError::Denied)));
        assert!(d.path().join(".env").exists());
        assert!(trash_entry(&r, &vp("nope.md"), &DirTrasher::new(td.path())).is_err());
    }
    #[test]
    fn trash_root_refused() {
        // A VaultPath cannot name the root (empty / "." rejected at parse).
        assert!(VaultPath::parse(".").is_err());
        assert!(VaultPath::parse("").is_err());
    }
    #[test]
    fn source_has_no_permanent_delete() {
        let src = include_str!("../src/ops.rs");
        let code: Vec<&str> = src.lines().filter(|l| !l.trim_start().starts_with("//")).collect();
        let joined = code.join("\n");
        assert_eq!(joined.matches("remove_dir_all(").count(), 0);
        assert_eq!(joined.matches("remove_file(").count(), 1, "only the rename source removal");
    }
}
