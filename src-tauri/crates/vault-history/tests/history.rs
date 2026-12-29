use vault_history::policy::{INTERVAL_MS, RETENTION_MS};
use vault_history::{FixedClock, HistoryError, HistoryStore};

const V: &str = "vault0000000000a";

fn open() -> (tempfile::TempDir, FixedClock, HistoryStore) {
    let d = tempfile::tempdir().unwrap();
    let c = FixedClock::new(10_000_000_000);
    let s = HistoryStore::open(&d.path().join("h.sqlite3"), Box::new(c.clone())).unwrap();
    (d, c, s)
}

#[test]
fn first_snapshot_is_taken() {
    let (_d, _c, s) = open();
    assert!(s.maybe_snapshot(V, "a.md", "one").unwrap());
    assert_eq!(s.list(V, "a.md").unwrap().len(), 1);
}

#[test]
fn within_five_minutes_is_skipped_at_five_is_taken() {
    let (_d, c, s) = open();
    assert!(s.maybe_snapshot(V, "a.md", "one").unwrap());
    c.advance(INTERVAL_MS - 1);
    assert!(!s.maybe_snapshot(V, "a.md", "two").unwrap());
    c.advance(1);
    assert!(s.maybe_snapshot(V, "a.md", "two").unwrap());
    assert_eq!(s.list(V, "a.md").unwrap().len(), 2);
}

#[test]
fn identical_content_is_deduped_even_after_interval() {
    let (_d, c, s) = open();
    assert!(s.maybe_snapshot(V, "a.md", "same").unwrap());
    c.advance(INTERVAL_MS * 2);
    assert!(!s.maybe_snapshot(V, "a.md", "same").unwrap());
    assert!(!s.snapshot_now(V, "a.md", "same").unwrap());
}

#[test]
fn snapshot_now_ignores_throttle() {
    let (_d, _c, s) = open();
    assert!(s.maybe_snapshot(V, "a.md", "one").unwrap());
    assert!(s.snapshot_now(V, "a.md", "two").unwrap());
    assert_eq!(s.list(V, "a.md").unwrap().len(), 2);
}

#[test]
fn only_md_and_canvas_case_insensitive() {
    let (_d, _c, s) = open();
    assert!(!s.maybe_snapshot(V, "a.txt", "x").unwrap());
    assert!(!s.maybe_snapshot(V, "a.base", "x").unwrap());
    assert!(s.maybe_snapshot(V, "A.MD", "x").unwrap());
    assert!(s.maybe_snapshot(V, "b.Canvas", "{}").unwrap());
}

#[test]
fn size_cap_five_mib() {
    let (_d, _c, s) = open();
    assert!(!s.maybe_snapshot(V, "big.md", &"a".repeat(5 * 1024 * 1024 + 1)).unwrap());
    assert!(s.maybe_snapshot(V, "big.md", &"a".repeat(5 * 1024 * 1024)).unwrap());
}

#[test]
fn empty_content_is_snapshotted() {
    let (_d, _c, s) = open();
    assert!(s.maybe_snapshot(V, "e.md", "").unwrap());
    let e = &s.list(V, "e.md").unwrap()[0];
    assert_eq!(e.size, 0);
    assert_eq!(s.read(V, e.id).unwrap(), "");
}

#[test]
fn list_is_newest_first_and_capped_at_200() {
    let (_d, c, s) = open();
    for i in 0..205 {
        c.advance(1000);
        assert!(s.snapshot_now(V, "a.md", &format!("v{i}")).unwrap());
    }
    let l = s.list(V, "a.md").unwrap();
    assert_eq!(l.len(), 200);
    assert!(l.windows(2).all(|w| w[0].ts > w[1].ts));
    assert_eq!(s.read(V, l[0].id).unwrap(), "v204");
    assert_eq!(l[0].size, 4);
}

#[test]
fn roundtrip_is_byte_exact_for_crlf_bom_emoji() {
    let (_d, _c, s) = open();
    let text = "\u{feff}line one\r\nlínea dos 日本語 \u{1F600}\r\nlast";
    assert!(s.maybe_snapshot(V, "n.md", text).unwrap());
    let e = &s.list(V, "n.md").unwrap()[0];
    let back = s.read(V, e.id).unwrap();
    assert_eq!(back.as_bytes(), text.as_bytes());
    assert_eq!(e.size as usize, text.len());
}

#[test]
fn cross_vault_isolation() {
    let (_d, _c, s) = open();
    s.maybe_snapshot(V, "a.md", "secret").unwrap();
    let id = s.list(V, "a.md").unwrap()[0].id;
    assert!(s.list("other", "a.md").unwrap().is_empty());
    assert!(matches!(s.read("other", id), Err(HistoryError::NotFound)));
    assert_eq!(s.read(V, id).unwrap(), "secret");
}

#[test]
fn per_path_cadence_is_independent() {
    let (_d, _c, s) = open();
    assert!(s.maybe_snapshot(V, "a.md", "x").unwrap());
    assert!(s.maybe_snapshot(V, "b.md", "x").unwrap());
}

#[test]
fn sweep_boundary_at_exactly_seven_days() {
    let (_d, c, s) = open();
    s.maybe_snapshot(V, "a.md", "old").unwrap();
    c.advance(RETENTION_MS);
    assert_eq!(s.sweep().unwrap(), 0, "exactly 7 days is kept");
    c.advance(1);
    assert_eq!(s.sweep().unwrap(), 1);
    assert!(s.list(V, "a.md").unwrap().is_empty());
}

#[test]
fn sweep_runs_on_open() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("h.sqlite3");
    let c = FixedClock::new(1_000_000_000_000);
    {
        let s = HistoryStore::open(&p, Box::new(c.clone())).unwrap();
        s.maybe_snapshot(V, "a.md", "old").unwrap();
    }
    c.advance(RETENTION_MS + 1);
    let s = HistoryStore::open(&p, Box::new(c)).unwrap();
    assert!(s.list(V, "a.md").unwrap().is_empty());
}

#[test]
fn newer_user_version_is_refused_and_untouched() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("h.sqlite3");
    {
        let conn = rusqlite::Connection::open(&p).unwrap();
        conn.execute_batch("PRAGMA user_version = 7; CREATE TABLE marker(x);").unwrap();
    }
    let r = HistoryStore::open(&p, Box::new(FixedClock::new(0)));
    assert!(matches!(r, Err(HistoryError::UnsupportedVersion)));
    let conn = rusqlite::Connection::open(&p).unwrap();
    let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(v, 7);
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name='snapshots'", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
}

#[test]
fn sets_user_version_one() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("h.sqlite3");
    drop(HistoryStore::open(&p, Box::new(FixedClock::new(0))).unwrap());
    let conn = rusqlite::Connection::open(&p).unwrap();
    assert_eq!(conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
}

#[cfg(unix)]
#[test]
fn db_file_is_mode_0600_and_no_sidecars() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("h.sqlite3");
    let s = HistoryStore::open(&p, Box::new(FixedClock::new(5))).unwrap();
    s.maybe_snapshot(V, "a.md", "x").unwrap();
    assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(!d.path().join("h.sqlite3-wal").exists() && !d.path().join("h.sqlite3-shm").exists());
}

#[cfg(unix)]
#[test]
fn existing_loose_file_is_tightened() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("h.sqlite3");
    std::fs::write(&p, b"").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
    drop(HistoryStore::open(&p, Box::new(FixedClock::new(5))).unwrap());
    assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn corrupt_blob_returns_err_without_panic() {
    let (_d, _c, s) = open();
    s.maybe_snapshot(V, "a.md", "hello").unwrap();
    let id = s.list(V, "a.md").unwrap()[0].id;
    s.corrupt_for_test(id).unwrap();
    assert!(matches!(s.read(V, id), Err(HistoryError::Corrupt)));
}

#[test]
fn debug_prints_counts_only() {
    let (_d, _c, s) = open();
    s.maybe_snapshot(V, "private-name.md", "private-body").unwrap();
    let d = format!("{s:?}");
    assert!(d.contains("snapshots: 1") && !d.contains("private"));
}
