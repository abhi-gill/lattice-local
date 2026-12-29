use brain_client::id::BrainId;
use brain_client::store::{cache_key, BrainStore, StoreError};
use serde_json::json;

fn id(s: &str) -> BrainId {
    BrainId::parse(s).unwrap()
}

#[cfg(unix)]
#[test]
fn open_creates_private_files() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let a = id("a");
    let _s = BrainStore::open(t.path(), &a, "fp1").unwrap();
    let dir = t.path().join("brains/a");
    let db = dir.join("brain.db");
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(std::fs::metadata(&db).unwrap().permissions().mode() & 0o777, 0o600);
    // reopen ok
    let s = BrainStore::open(t.path(), &a, "ignored").unwrap();
    assert_eq!(s.meta_endpoint_fp().unwrap(), "fp1");
    s.set_endpoint_fp("fp2").unwrap();
    assert_eq!(s.meta_endpoint_fp().unwrap(), "fp2");
}

#[test]
fn wrong_brain_open_fails_and_does_not_modify() {
    let t = tempfile::tempdir().unwrap();
    drop(BrainStore::open(t.path(), &id("a"), "fp").unwrap());
    let src = t.path().join("brains/a/brain.db");
    let bdir = t.path().join("brains/b");
    std::fs::create_dir_all(&bdir).unwrap();
    let dst = bdir.join("brain.db");
    std::fs::copy(&src, &dst).unwrap();
    let before = std::fs::read(&dst).unwrap();
    let r = BrainStore::open(t.path(), &id("b"), "fp");
    assert!(matches!(r, Err(StoreError::WrongBrain)));
    assert_eq!(std::fs::read(&dst).unwrap(), before);
}

#[test]
fn delete_dir_removes_everything() {
    let t = tempfile::tempdir().unwrap();
    let a = id("a");
    BrainStore::delete_dir(t.path(), &a).unwrap(); // nothing exists
    drop(BrainStore::open(t.path(), &a, "fp").unwrap());
    assert!(t.path().join("brains/a/brain.db").exists());
    BrainStore::delete_dir(t.path(), &a).unwrap();
    assert!(!t.path().join("brains/a").exists());
    BrainStore::delete_dir(t.path(), &a).unwrap();
}

fn seed(s: &BrainStore, rid: &str, state: &str, fp: &str) -> Result<usize, brain_client::store::StoreError> {
    s.with_conn(|c| {
        c.execute(
            "INSERT INTO outbox(client_request_id, tool, args_json, endpoint_fp, state, created_at) VALUES(?1,'t','{}',?2,?3,0)",
            rusqlite::params![rid, fp, state],
        )
    })
}

#[test]
fn outbox_rejects_unknown_state() {
    let t = tempfile::tempdir().unwrap();
    let s = BrainStore::open(t.path(), &id("a"), "fp").unwrap();
    assert!(seed(&s, "r1", "bogus", "fp").is_err());
    for (i, st) in ["pending", "sending", "sent", "failed", "uncertain", "held", "blocked_auth"].iter().enumerate() {
        seed(&s, &format!("ok{i}"), st, "fp").unwrap();
    }
}

#[test]
fn outbox_hold_mismatched_only_touches_mismatches() {
    let t = tempfile::tempdir().unwrap();
    let s = BrainStore::open(t.path(), &id("a"), "cur").unwrap();
    seed(&s, "1", "pending", "old").unwrap();
    seed(&s, "2", "failed", "old").unwrap();
    seed(&s, "3", "blocked_auth", "old").unwrap();
    seed(&s, "4", "pending", "cur").unwrap();
    seed(&s, "5", "sent", "old").unwrap();
    seed(&s, "6", "uncertain", "old").unwrap();
    assert_eq!(s.outbox_hold_mismatched("cur").unwrap(), 3);
    let states: Vec<(String, String)> = s
        .with_conn(|c| {
            let mut st = c.prepare("SELECT client_request_id, state FROM outbox ORDER BY id")?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>();
            v
        })
        .unwrap();
    let get = |k: &str| states.iter().find(|(r, _)| r == k).unwrap().1.clone();
    assert_eq!(get("1"), "held");
    assert_eq!(get("2"), "held");
    assert_eq!(get("3"), "held");
    assert_eq!(get("4"), "pending");
    assert_eq!(get("5"), "sent");
    assert_eq!(get("6"), "uncertain");
}

#[test]
fn cache_key_is_arg_order_independent() {
    let k1 = cache_key("search", &json!({"q": "x", "n": 3, "o": {"a": 1, "b": 2}}));
    let k2 = cache_key("search", &json!({"o": {"b": 2, "a": 1}, "n": 3, "q": "x"}));
    assert_eq!(k1, k2);
    assert_ne!(k1, cache_key("recall", &json!({"q": "x", "n": 3, "o": {"a": 1, "b": 2}})));
    assert_ne!(k1, cache_key("search", &json!({"q": "y"})));
}

#[test]
fn non_cacheable_not_stored() {
    let t = tempfile::tempdir().unwrap();
    let s = BrainStore::open(t.path(), &id("a"), "fp").unwrap();
    assert!(!s.cache_put("k", "search", b"v", None, false).unwrap());
    assert!(s.cache_get("k", 0).unwrap().is_none());
    assert!(s.cache_put("k", "search", b"v", None, true).unwrap());
    assert_eq!(s.cache_get("k", 0).unwrap().unwrap().value, b"v");
    // oversize rejected
    let big = vec![0u8; 5 * 1024 * 1024 + 1];
    assert!(!s.cache_put("big", "search", &big, None, true).unwrap());
}

#[test]
fn expired_entry_returned_flagged() {
    let t = tempfile::tempdir().unwrap();
    let s = BrainStore::open(t.path(), &id("a"), "fp").unwrap();
    s.cache_put("k", "search", b"v", Some(60), true).unwrap();
    let fresh = s.cache_get("k", i64::MAX / 2).unwrap().unwrap();
    assert!(fresh.expired);
    assert_eq!(fresh.value, b"v");
    let hit = s.cache_get("k", fresh.fetched_at + 10).unwrap().unwrap();
    assert!(!hit.expired);
    s.cache_put("n", "search", b"v", None, true).unwrap();
    assert!(!s.cache_get("n", i64::MAX / 2).unwrap().unwrap().expired);
}

#[test]
fn eviction_respects_cap() {
    let t = tempfile::tempdir().unwrap();
    let s = BrainStore::open(t.path(), &id("a"), "fp").unwrap().with_cache_cap(250);
    for k in ["k1", "k2", "k3"] {
        assert!(s.cache_put(k, "x", &[0u8; 100], None, true).unwrap());
    }
    assert!(s.cache_get("k1", 0).unwrap().is_none(), "oldest evicted");
    assert!(s.cache_get("k2", 0).unwrap().is_some());
    assert!(s.cache_get("k3", 0).unwrap().is_some());
    let total: i64 = s.with_conn(|c| c.query_row("SELECT SUM(bytes) FROM cache", [], |r| r.get(0))).unwrap();
    assert!(total <= 250);
    s.cache_purge_kind("x").unwrap();
    assert!(s.cache_get("k3", 0).unwrap().is_none());
    s.cache_put("z", "y", b"1", None, true).unwrap();
    s.cache_clear().unwrap();
    assert!(s.cache_get("z", 0).unwrap().is_none());
}

#[test]
fn stores_for_two_brains_are_disjoint() {
    let t = tempfile::tempdir().unwrap();
    let a = BrainStore::open(t.path(), &id("a"), "fp").unwrap();
    let b = BrainStore::open(t.path(), &id("b"), "fp").unwrap();
    let key = cache_key("search", &json!({"q": "secret"}));
    a.cache_put(&key, "search", b"a-data", None, true).unwrap();
    assert!(a.cache_get(&key, 0).unwrap().is_some());
    assert!(b.cache_get(&key, 0).unwrap().is_none());
}

/// A schema-v1 file (no `idempotent` column) opens, gains the column with default 0 and keeps its rows.
#[test]
fn migrates_v1_to_v2() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("brains/a");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("brain.db");
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(
            "CREATE TABLE meta(brain_id TEXT NOT NULL, created_at INTEGER NOT NULL, endpoint_fp TEXT NOT NULL);
             CREATE TABLE cache(key TEXT PRIMARY KEY, kind TEXT NOT NULL, value BLOB NOT NULL,
                                fetched_at INTEGER NOT NULL, ttl_s INTEGER, bytes INTEGER NOT NULL);
             CREATE TABLE outbox(id INTEGER PRIMARY KEY, client_request_id TEXT NOT NULL UNIQUE,
                                 tool TEXT NOT NULL, args_json TEXT NOT NULL, endpoint_fp TEXT NOT NULL,
                                 state TEXT NOT NULL CHECK(state IN ('pending','sending','sent','failed','uncertain','held','blocked_auth')),
                                 attempts INTEGER NOT NULL DEFAULT 0, next_attempt_at INTEGER,
                                 last_error TEXT, created_at INTEGER NOT NULL, sent_at INTEGER);
             INSERT INTO meta VALUES('a', 0, 'fp');
             INSERT INTO outbox(client_request_id, tool, args_json, endpoint_fp, state, created_at) VALUES('r1','t','{}','fp','pending',0);
             PRAGMA user_version = 1;",
        )
        .unwrap();
    }
    let s = BrainStore::open(t.path(), &id("a"), "ignored").unwrap();
    let (ver, idem, n): (i64, i64, i64) = s
        .with_conn(|c| {
            Ok((
                c.query_row("PRAGMA user_version", [], |r| r.get(0))?,
                c.query_row("SELECT idempotent FROM outbox WHERE client_request_id='r1'", [], |r| r.get(0))?,
                c.query_row("SELECT COUNT(*) FROM outbox", [], |r| r.get(0))?,
            ))
        })
        .unwrap();
    // a v1 file is migrated through v2 (idempotent column) to v3 (the dashboard tables, LCC-30)
    assert_eq!((ver, idem, n), (3, 0, 1));
    assert_eq!(s.dash_section("overview").unwrap().state, brain_client::dash::SectionState::Unread);
    drop(s);
    // reopening a v3 file is a no-op
    assert!(BrainStore::open(t.path(), &id("a"), "ignored").is_ok());
}
