//! Rust-side vault index state: the scan runs off the UI thread, every mutation produces at most one
//! seq-numbered `index:changed` delta, and the full state is only ever handed out as a snapshot that
//! the `index_snapshot` command streams over a Channel. Logging here is count-only.

use crate::events::{self, CountMap, IndexChanged, IndexFileEntry, IndexReady};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;
use tauri::{AppHandle, Manager, Runtime};
use vault_fs::{VaultPath, VaultRoot};
use vault_index::{Delta, Index};

/// How long `index_snapshot` waits for a scan that is still running.
pub const SNAPSHOT_WAIT: Duration = Duration::from_secs(30);
/// Files per `files` chunk on the snapshot channel.
pub const CHUNK_FILES: usize = 300;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    #[default]
    Idle,
    Scanning,
    Ready,
}

#[derive(Default)]
struct Slot {
    phase: Phase,
    index: Option<Index>,
    seq: u64,
    generation: u64,
    /// Paths touched while the first scan was still running; folded in silently on completion.
    dirty: BTreeSet<String>,
}

#[derive(Default)]
struct Shared {
    slot: Mutex<Slot>,
    cv: Condvar,
}

/// Cheap to clone (an `Arc`); managed by Tauri and cloned into blocking tasks.
#[derive(Clone, Default)]
pub struct IndexState(Arc<Shared>);

/// A consistent copy of the whole index taken under one short lock.
pub struct Snapshot {
    pub seq: u64,
    pub files: Vec<IndexFileEntry>,
    pub resolved: BTreeMap<String, CountMap>,
    pub unresolved: BTreeMap<String, CountMap>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SnapshotError {
    /// No vault is open (no scan started).
    NoIndex,
    /// The scan did not finish within the wait bound.
    Timeout,
}

fn hidden(path: &str) -> bool {
    path.split('/').any(|c| c.starts_with('.'))
}

fn lock(s: &Shared) -> MutexGuard<'_, Slot> {
    s.slot.lock().unwrap_or_else(|p| p.into_inner())
}

fn is_empty(d: &Delta) -> bool {
    d.upserts.is_empty() && d.removes.is_empty() && d.resolved.is_empty() && d.unresolved.is_empty()
}

/// Later wins; an upsert cancels an earlier remove of the same path and vice versa.
fn merge(into: &mut Delta, d: Delta) {
    for (p, m) in d.upserts {
        into.removes.retain(|r| r != &p);
        into.upserts.retain(|(q, _)| q != &p);
        into.upserts.push((p, m));
    }
    for r in d.removes {
        into.upserts.retain(|(q, _)| q != &r);
        if !into.removes.contains(&r) {
            into.removes.push(r);
        }
    }
    into.resolved.extend(d.resolved);
    into.unresolved.extend(d.unresolved);
}

fn under(idx: &Index, prefix: &str) -> Vec<String> {
    let p = format!("{prefix}/");
    idx.files().paths().filter(|f| f.starts_with(&p)).cloned().collect()
}

/// Every path whose index entry may change when `old` disappears and/or `new` appears
/// (folders expand to their contents).
fn expand(idx: &Index, root: &VaultRoot, old: Option<&str>, new: Option<&str>) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(o) = old {
        v.push(o.to_string());
        v.extend(under(idx, o));
    }
    if let Some(n) = new {
        v.push(n.to_string());
        let is_dir = VaultPath::parse(n)
            .ok()
            .and_then(|vp| root.resolve(&vp).ok())
            .is_some_and(|p| p.is_dir());
        if is_dir {
            let p = format!("{n}/");
            if let Ok(entries) = vault_fs::list(root) {
                v.extend(entries.into_iter().map(|e| e.path).filter(|f| f.starts_with(&p)));
            }
        }
    }
    v
}

fn to_changed(idx: &Index, seq: u64, d: Delta) -> IndexChanged {
    let upserts = d
        .upserts
        .into_iter()
        .map(|(path, meta)| {
            let (mtime, size) = idx.file_info(&path).map_or((0, 0), |i| (i.mtime_ms, i.size));
            IndexFileEntry { path, mtime, size, cache: Some(meta) }
        })
        .collect();
    IndexChanged { seq, upserts, removes: d.removes, resolved: d.resolved, unresolved: d.unresolved }
}

/// (old, new) pairs: `(None, Some(p))` create/modify, `(Some(p), None)` delete, both for a rename.
pub type Move = (Option<String>, Option<String>);

impl IndexState {
    /// Start (or restart) a scan; returns its generation. A new vault resets seq, an overflow rebuild keeps it.
    pub fn begin_scan(&self, reset_seq: bool) -> u64 {
        let mut s = lock(&self.0);
        s.generation += 1;
        s.phase = Phase::Scanning;
        s.index = None;
        s.dirty.clear();
        if reset_seq {
            s.seq = 0;
        }
        s.generation
    }

    /// Store a finished scan unless a newer one superseded it. Returns the seq to announce in `index:ready`.
    pub fn finish_scan(&self, root: &VaultRoot, generation: u64, scanned: Option<Index>) -> Option<u64> {
        let mut s = lock(&self.0);
        if s.generation != generation {
            return None;
        }
        let mut idx = scanned.unwrap_or_default();
        // Fold in changes that landed mid-scan without bumping seq: the snapshot already contains them.
        for p in std::mem::take(&mut s.dirty) {
            if !hidden(&p) {
                let _ = idx.rescan_one(root, &p);
            }
        }
        s.index = Some(idx);
        s.phase = Phase::Ready;
        let seq = s.seq;
        drop(s);
        self.0.cv.notify_all();
        Some(seq)
    }

    pub fn is_ready(&self) -> bool {
        lock(&self.0).phase == Phase::Ready
    }

    pub fn seq(&self) -> u64 {
        lock(&self.0).seq
    }

    /// Apply filesystem moves, bump seq by exactly one when anything changed and hand the delta to
    /// `emit` while still holding the lock, so emission order equals seq order.
    pub fn apply_moves(&self, root: &VaultRoot, moves: &[Move], emit: &mut dyn FnMut(IndexChanged)) {
        let mut s = lock(&self.0);
        match s.phase {
            Phase::Idle => return,
            Phase::Scanning => {
                for (o, n) in moves {
                    s.dirty.extend(o.iter().chain(n.iter()).cloned());
                }
                return;
            }
            Phase::Ready => {}
        }
        let Some(idx) = s.index.as_mut() else { return };
        let mut paths: Vec<String> = Vec::new();
        for (o, n) in moves {
            paths.extend(expand(idx, root, o.as_deref(), n.as_deref()));
        }
        let mut seen = BTreeSet::new();
        let mut merged = Delta::default();
        for p in paths {
            if hidden(&p) || !seen.insert(p.clone()) {
                continue;
            }
            if let Ok(d) = idx.rescan_one(root, &p) {
                merge(&mut merged, d);
            }
        }
        if is_empty(&merged) {
            return;
        }
        s.seq += 1;
        let seq = s.seq;
        let Some(idx) = s.index.as_ref() else { return };
        emit(to_changed(idx, seq, merged));
    }

    /// Lowercase, `#`-less tags per note, copied under one short lock (for `tag:` search filters).
    /// Empty when no index is available; never waits for a running scan.
    pub fn tag_sets(&self) -> HashMap<String, HashSet<String>> {
        let s = lock(&self.0);
        let Some(idx) = s.index.as_ref() else { return HashMap::new() };
        let mut out = HashMap::new();
        for p in idx.files().paths() {
            let Some(m) = idx.metadata(p) else { continue };
            let set: HashSet<String> = m
                .tags
                .iter()
                .map(|t| t.tag.trim_start_matches('#').to_lowercase())
                .chain(m.frontmatter_tags.iter().map(|t| t.trim_start_matches('#').to_lowercase()))
                .collect();
            if !set.is_empty() {
                out.insert(p.clone(), set);
            }
        }
        out
    }

    /// Wait (bounded) for the index and copy it out. Never holds the lock while the caller sends.
    pub fn snapshot(&self, wait: Duration) -> Result<Snapshot, SnapshotError> {
        let mut s = lock(&self.0);
        if s.phase == Phase::Idle {
            return Err(SnapshotError::NoIndex);
        }
        if s.phase == Phase::Scanning {
            let (g, res) = self
                .0
                .cv
                .wait_timeout_while(s, wait, |s| s.phase == Phase::Scanning)
                .unwrap_or_else(|p| p.into_inner());
            s = g;
            if res.timed_out() && s.phase == Phase::Scanning {
                return Err(SnapshotError::Timeout);
            }
        }
        let Some(idx) = s.index.as_ref() else { return Err(SnapshotError::NoIndex) };
        let mut paths: Vec<&String> = idx.files().paths().collect();
        paths.sort();
        let files = paths
            .into_iter()
            .map(|p| {
                let (mtime, size) = idx.file_info(p).map_or((0, 0), |i| (i.mtime_ms, i.size));
                IndexFileEntry { path: p.clone(), mtime, size, cache: idx.metadata(p).cloned() }
            })
            .collect();
        let resolved = idx.resolved_links().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let unresolved = idx.unresolved_links().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        Ok(Snapshot { seq: s.seq, files, resolved, unresolved })
    }
}

/// Scan the vault on a blocking thread, then store it and emit `index:ready`. The UI never waits on this.
pub fn spawn_scan<R: Runtime>(app: &AppHandle<R>, root: VaultRoot, reset_seq: bool) {
    let state = app.state::<IndexState>().inner().clone();
    let generation = state.begin_scan(reset_seq);
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let scanned = match Index::from_scan(&root) {
            Ok(i) => Some(i),
            Err(_) => {
                tracing::warn!("index: scan failed");
                None
            }
        };
        if let Some(seq) = state.finish_scan(&root, generation, scanned) {
            if events::emit_index_ready(&app, IndexReady { seq }).is_err() {
                tracing::warn!("index: ready emit failed");
            }
        }
    });
}

/// Apply moves for the open vault and emit the resulting delta, if any.
pub fn notify<R: Runtime>(app: &AppHandle<R>, root: &VaultRoot, moves: &[Move]) {
    let state = app.state::<IndexState>().inner().clone();
    state.apply_moves(root, moves, &mut |c| {
        if events::emit_index_changed(app, c).is_err() {
            tracing::warn!("index: delta emit failed");
        }
    });
}

/// Watcher batch: one merged delta per batch; overflow rebuilds the index and announces `index:ready`.
pub fn on_watcher_batch<R: Runtime>(app: &AppHandle<R>, root: &VaultRoot, batch: &events::FileChangedBatch) {
    if batch.overflow {
        spawn_scan(app, root.clone(), false);
        return;
    }
    notify(app, root, &batch_moves(batch));
}

pub fn batch_moves(batch: &events::FileChangedBatch) -> Vec<Move> {
    use events::ChangeKind::*;
    batch
        .changes
        .iter()
        .map(|c| match c.kind {
            Created | Modified => (None, Some(c.path.clone())),
            Deleted => (Some(c.path.clone()), None),
            Renamed => (c.from.clone(), Some(c.path.clone())),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{ChangeKind, FileChange, FileChangedBatch};
    use tauri::ipc::{Channel, InvokeResponseBody};

    fn vault(files: &[(&str, &str)]) -> (tempfile::TempDir, VaultRoot) {
        let d = tempfile::tempdir().unwrap();
        for (p, t) in files {
            let abs = d.path().join(p);
            std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
            std::fs::write(abs, t).unwrap();
        }
        let root = VaultRoot::new(d.path()).unwrap();
        (d, root)
    }

    fn ready(root: &VaultRoot) -> IndexState {
        let st = IndexState::default();
        let g = st.begin_scan(true);
        assert_eq!(st.finish_scan(root, g, Some(Index::from_scan(root).unwrap())), Some(0));
        st
    }

    fn apply(st: &IndexState, root: &VaultRoot, moves: &[Move]) -> Vec<IndexChanged> {
        let mut out = Vec::new();
        st.apply_moves(root, moves, &mut |c| out.push(c));
        out
    }

    fn modified(p: &str) -> Move {
        (None, Some(p.to_string()))
    }

    #[test]
    fn scan_completes_off_thread_and_snapshot_waits_for_it() {
        let (_d, root) = vault(&[("a.md", "[[b]]"), ("b.md", "x")]);
        let st = IndexState::default();
        assert_eq!(st.snapshot(Duration::from_millis(10)).err(), Some(SnapshotError::NoIndex));
        let g = st.begin_scan(true);
        assert!(!st.is_ready());
        assert_eq!(st.snapshot(Duration::from_millis(30)).err(), Some(SnapshotError::Timeout));
        let st2 = st.clone();
        let root2 = root.clone();
        let h = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            st2.finish_scan(&root2, g, Some(Index::from_scan(&root2).unwrap()))
        });
        let snap = st.snapshot(Duration::from_secs(5)).unwrap();
        assert_eq!(h.join().unwrap(), Some(0));
        assert_eq!(snap.files.len(), 2);
        assert_eq!(snap.resolved["a.md"]["b.md"], 1);
        assert!(st.is_ready());
    }

    #[test]
    fn stale_scan_generation_is_discarded() {
        let (_d, root) = vault(&[("a.md", "x")]);
        let st = IndexState::default();
        let g1 = st.begin_scan(true);
        let _g2 = st.begin_scan(true);
        assert_eq!(st.finish_scan(&root, g1, Some(Index::new())), None);
        assert!(!st.is_ready());
    }

    #[test]
    fn seq_is_strictly_increasing_by_one() {
        let (d, root) = vault(&[("a.md", "one"), ("b.md", "two")]);
        let st = ready(&root);
        std::fs::write(d.path().join("a.md"), "one more").unwrap();
        let e1 = apply(&st, &root, &[modified("a.md")]);
        std::fs::write(d.path().join("b.md"), "two more").unwrap();
        let e2 = apply(&st, &root, &[modified("b.md")]);
        assert_eq!((e1[0].seq, e2[0].seq), (1, 2));
        assert_eq!(st.seq(), 2);
    }

    #[test]
    fn write_adding_a_link_emits_delta_with_source_resolved() {
        let (d, root) = vault(&[("a.md", "plain"), ("Other.md", "o")]);
        let st = ready(&root);
        std::fs::write(d.path().join("a.md"), "see [[Other]] and [[Missing]]").unwrap();
        let e = apply(&st, &root, &[modified("a.md")]);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].upserts[0].path, "a.md");
        assert!(e[0].upserts[0].cache.is_some());
        assert_eq!(e[0].resolved["a.md"].as_ref().unwrap()["Other.md"], 1);
        assert_eq!(e[0].unresolved["a.md"].as_ref().unwrap()["Missing"], 1);
    }

    #[test]
    fn trash_emits_remove_and_unresolves_mentioning_sources() {
        let (d, root) = vault(&[("a.md", "[[Other]]"), ("Other.md", "o")]);
        let st = ready(&root);
        std::fs::remove_file(d.path().join("Other.md")).unwrap();
        let e = apply(&st, &root, &[(Some("Other.md".into()), None)]);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].removes, vec!["Other.md".to_string()]);
        assert_eq!(e[0].resolved["Other.md"], None);
        assert!(e[0].resolved["a.md"].as_ref().unwrap().is_empty());
        assert_eq!(e[0].unresolved["a.md"].as_ref().unwrap()["Other"], 1);
    }

    #[test]
    fn folder_trash_removes_every_note_under_it_in_one_delta() {
        let (d, root) = vault(&[("dir/x.md", "1"), ("dir/y.md", "2"), ("keep.md", "3")]);
        let st = ready(&root);
        std::fs::remove_dir_all(d.path().join("dir")).unwrap();
        let e = apply(&st, &root, &[(Some("dir".into()), None)]);
        assert_eq!(e.len(), 1);
        let mut r = e[0].removes.clone();
        r.sort();
        assert_eq!(r, vec!["dir/x.md".to_string(), "dir/y.md".to_string()]);
    }

    #[test]
    fn rename_is_one_delta_with_remove_and_upsert() {
        let (d, root) = vault(&[("a.md", "hello")]);
        let st = ready(&root);
        std::fs::rename(d.path().join("a.md"), d.path().join("b.md")).unwrap();
        let e = apply(&st, &root, &[(Some("a.md".into()), Some("b.md".into()))]);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].removes, vec!["a.md".to_string()]);
        assert_eq!(e[0].upserts[0].path, "b.md");
    }

    #[test]
    fn empty_delta_is_suppressed_and_does_not_consume_seq() {
        let (_d, root) = vault(&[("a.md", "x")]);
        let st = ready(&root);
        assert!(apply(&st, &root, &[modified("nope.md")]).is_empty());
        assert!(apply(&st, &root, &[modified(".hidden/x.md")]).is_empty());
        assert!(apply(&st, &root, &[]).is_empty());
        assert_eq!(st.seq(), 0);
    }

    #[test]
    fn attachment_changes_file_set_without_metadata() {
        let (d, root) = vault(&[("a.md", "![[pic.png]]")]);
        let st = ready(&root);
        std::fs::write(d.path().join("pic.png"), [1u8, 2, 3]).unwrap();
        let e = apply(&st, &root, &[modified("pic.png")]);
        assert_eq!(e.len(), 1);
        assert!(e[0].upserts.is_empty());
        assert_eq!(e[0].resolved["a.md"].as_ref().unwrap()["pic.png"], 1);
        let snap = st.snapshot(Duration::from_secs(1)).unwrap();
        assert!(snap.files.iter().any(|f| f.path == "pic.png" && f.cache.is_none()));
    }

    #[test]
    fn batch_is_merged_into_a_single_event() {
        let (d, root) = vault(&[("a.md", "1"), ("b.md", "2")]);
        let st = ready(&root);
        std::fs::write(d.path().join("a.md"), "[[b]]").unwrap();
        std::fs::write(d.path().join("b.md"), "22").unwrap();
        std::fs::write(d.path().join("c.md"), "3").unwrap();
        let batch = FileChangedBatch {
            changes: ["a.md", "b.md", "c.md"]
                .iter()
                .map(|p| FileChange { path: (*p).into(), kind: ChangeKind::Modified, from: None })
                .collect(),
            overflow: false,
        };
        let e = apply(&st, &root, &batch_moves(&batch));
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].upserts.len(), 3);
        assert_eq!(e[0].seq, 1);
    }

    #[test]
    fn changes_during_first_scan_are_folded_in_silently() {
        let (d, root) = vault(&[("a.md", "old")]);
        let st = IndexState::default();
        let g = st.begin_scan(true);
        let scanned = Index::from_scan(&root).unwrap();
        std::fs::write(d.path().join("new.md"), "[[a]]").unwrap();
        assert!(apply(&st, &root, &[modified("new.md")]).is_empty());
        assert_eq!(st.finish_scan(&root, g, Some(scanned)), Some(0));
        let snap = st.snapshot(Duration::from_secs(1)).unwrap();
        assert!(snap.files.iter().any(|f| f.path == "new.md"));
        assert_eq!(snap.seq, 0);
    }

    #[test]
    fn snapshot_over_a_channel_streams_files_graph_done_in_order() {
        let files: Vec<(String, String)> = (0..650).map(|i| (format!("n{i:03}.md"), "[[n000]]".to_string())).collect();
        let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let (_d, root) = vault(&refs);
        let st = ready(&root);
        let msgs = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
        let sink = msgs.clone();
        let ch = Channel::<crate::commands::index::IndexChunk>::new(move |b| {
            if let InvokeResponseBody::Json(s) = b {
                sink.lock().unwrap().push(serde_json::from_str(&s).unwrap());
            }
            Ok(())
        });
        let snap = st.snapshot(Duration::from_secs(1)).unwrap();
        crate::commands::index::stream_snapshot(snap, &mut |c| ch.send(c).map_err(|_| crate::commands::index::StreamClosed)).unwrap();
        let m = msgs.lock().unwrap();
        let kinds: Vec<&str> = m.iter().map(|v| v["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["files", "files", "files", "graph", "done"]);
        assert_eq!(m[0]["files"].as_array().unwrap().len(), CHUNK_FILES);
        assert_eq!(m[2]["files"].as_array().unwrap().len(), 650 - 2 * CHUNK_FILES);
        assert_eq!(m[4]["seq"], 0);
        assert!(m[3]["resolved"]["n001.md"]["n000.md"] == 1);
    }

    #[test]
    fn index_ready_event_reaches_the_window() {
        use tauri::test::{mock_builder, mock_context, noop_assets};
        use tauri::{Listener, WebviewWindowBuilder};
        let (_d, root) = vault(&[("a.md", "x")]);
        let app = mock_builder().manage(IndexState::default()).build(mock_context(noop_assets())).unwrap();
        let wv = WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        wv.listen(events::INDEX_READY, move |e| {
            let _ = tx.send(e.payload().to_string());
        });
        spawn_scan(app.handle(), root, true);
        let payload = rx.recv_timeout(Duration::from_secs(10)).expect("index:ready");
        assert_eq!(payload, r#"{"seq":0}"#);
        assert!(app.state::<IndexState>().is_ready());
    }
}
