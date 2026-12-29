//! `search_vault` / `search_cancel`: global content search streamed over a Channel (never `emit`).
//! No query text, path or content is logged anywhere on this path.

use crate::error::AppError;
use crate::index_state::IndexState;
use crate::search_state::SearchState;
use crate::state::VaultState;
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use tauri::ipc::Channel;
use tauri::State;
use vault_search::{
    parse_query, search, validate, FileResult, QueryError, SearchError, SearchOptions, DEFAULT_LIMIT_MATCHES,
};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchOptionsArg {
    pub match_case: bool,
    pub regex: bool,
    pub limit_matches: Option<usize>,
}

/// Wire format: `batch`* then exactly one `done`. Every event carries the search id.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SearchEvent {
    Batch { id: u64, results: Vec<FileResult> },
    Done { id: u64, truncated: bool, cancelled: bool, files: usize, matches: usize },
}

/// Returns false once the receiving end is gone (the search is then cancelled).
pub type Emit = Box<dyn Fn(SearchEvent) -> bool + std::marker::Send + Sync>;

fn done(id: u64, truncated: bool, cancelled: bool, files: usize, matches: usize) -> SearchEvent {
    SearchEvent::Done { id, truncated, cancelled, files, matches }
}

/// Start a search and return its id immediately; the scan runs on a blocking thread.
pub fn start_search(
    vault: &VaultState,
    index: &IndexState,
    state: &SearchState,
    query: &str,
    options: &SearchOptionsArg,
    send: Emit,
) -> Result<u64, AppError> {
    let root = vault.get()?;
    let q = parse_query(query).map_err(|e| match e {
        QueryError::QueryTooLong => AppError::Invalid("query too long"),
        QueryError::TooManyTerms => AppError::Invalid("too many search terms"),
    })?;
    let opts = SearchOptions {
        match_case: options.match_case,
        regex: options.regex,
        limit_matches: options.limit_matches.unwrap_or(DEFAULT_LIMIT_MATCHES).clamp(1, DEFAULT_LIMIT_MATCHES),
    };
    validate(&q, &opts).map_err(|e| match e {
        SearchError::InvalidRegex => AppError::Invalid("invalid regular expression"),
        SearchError::Vault(v) => v.into(),
    })?;
    // Starting a search cancels the previous one, even for an empty query.
    let (id, cancel) = state.begin();
    if q.terms.is_empty() {
        send(done(id, false, false, 0, 0));
        state.finish(id);
        return Ok(id);
    }
    let (state, index) = (state.clone(), index.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let tags = if q.tags.is_empty() { Default::default() } else { index.tag_sets() };
        let pred = move |path: &str, tag: &str| {
            let nested = format!("{tag}/");
            tags.get(path).is_some_and(|s| s.contains(tag) || s.iter().any(|t| t.starts_with(&nested)))
        };
        let result = search(&root, &q, &opts, &pred, &cancel, &mut |results| {
            if !send(SearchEvent::Batch { id, results }) {
                cancel.store(true, Ordering::SeqCst);
            }
        });
        let ev = match result {
            Ok(s) => done(id, s.truncated, s.cancelled, s.files, s.matches),
            Err(_) => done(id, false, false, 0, 0),
        };
        send(ev);
        state.finish(id);
    });
    Ok(id)
}

#[tauri::command]
pub async fn search_vault(
    query: String,
    options: SearchOptionsArg,
    on_event: Channel<SearchEvent>,
    vault: State<'_, VaultState>,
    index: State<'_, IndexState>,
    search: State<'_, SearchState>,
) -> Result<u64, AppError> {
    start_search(&vault, &index, &search, &query, &options, Box::new(move |e| on_event.send(e).is_ok()))
}

/// Cancel search `id` if it is the active one; unknown ids are ignored.
#[tauri::command]
pub fn search_cancel(id: u64, search: State<'_, SearchState>) {
    search.cancel(id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;
    use tauri::ipc::InvokeResponseBody;
    use vault_fs::VaultRoot;
    use vault_index::Index;

    struct Rig {
        _d: tempfile::TempDir,
        vault: VaultState,
        index: IndexState,
        state: SearchState,
    }

    fn rig(files: &[(&str, &str)]) -> Rig {
        let d = tempfile::tempdir().unwrap();
        for (p, t) in files {
            let abs = d.path().join(p);
            std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
            std::fs::write(abs, t).unwrap();
        }
        let root = VaultRoot::new(d.path()).unwrap();
        let index = IndexState::default();
        let g = index.begin_scan(true);
        index.finish_scan(&root, g, Some(Index::from_scan(&root).unwrap()));
        let vault = VaultState::default();
        vault.set(root);
        Rig { _d: d, vault, index, state: SearchState::default() }
    }

    fn opts() -> SearchOptionsArg {
        SearchOptionsArg { match_case: false, regex: false, limit_matches: None }
    }

    /// A real tauri Channel whose JSON messages are forwarded to a std channel.
    fn collecting() -> (Emit, mpsc::Receiver<serde_json::Value>) {
        let (tx, rx) = mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let ch = Channel::<SearchEvent>::new(move |b| {
            if let InvokeResponseBody::Json(s) = b {
                let _ = tx.lock().unwrap().send(serde_json::from_str(&s).unwrap());
            }
            Ok(())
        });
        (Box::new(move |e| ch.send(e).is_ok()), rx)
    }

    fn drain(rx: &mpsc::Receiver<serde_json::Value>) -> Vec<serde_json::Value> {
        let mut out = Vec::new();
        loop {
            let v = rx.recv_timeout(Duration::from_secs(10)).expect("done event");
            let done = v["kind"] == "done";
            out.push(v);
            if done {
                return out;
            }
        }
    }

    #[test]
    fn results_stream_in_batches_then_done() {
        let r = rig(&[("a.md", "needle one"), ("b.md", "needle two"), ("c.md", "nothing")]);
        let (send, rx) = collecting();
        let id = start_search(&r.vault, &r.index, &r.state, "needle", &opts(), send).unwrap();
        let ev = drain(&rx);
        let last = ev.last().unwrap();
        assert_eq!((last["id"].as_u64(), last["files"].as_u64(), last["matches"].as_u64()), (Some(id), Some(2), Some(2)));
        assert_eq!(last["truncated"], false);
        assert_eq!(ev[0]["kind"], "batch");
        let first = &ev[0]["results"][0];
        assert_eq!(first["path"], "a.md");
        assert_eq!(first["matches"][0]["preview"], "needle one");
        assert_eq!(first["matches"][0]["line"], 1);
    }

    #[test]
    fn starting_a_new_search_cancels_the_previous_one() {
        let s = SearchState::default();
        let (id1, f1) = s.begin();
        let (id2, f2) = s.begin();
        assert_ne!(id1, id2);
        assert!(f1.load(Ordering::SeqCst) && !f2.load(Ordering::SeqCst));
        // end to end: the second start returns a different id and both complete with a done event
        let r = rig(&[("a.md", "needle")]);
        let (send1, rx1) = collecting();
        let (send2, rx2) = collecting();
        let a = start_search(&r.vault, &r.index, &r.state, "needle", &opts(), send1).unwrap();
        let b = start_search(&r.vault, &r.index, &r.state, "needle", &opts(), send2).unwrap();
        assert_ne!(a, b);
        assert_eq!(drain(&rx1).last().unwrap()["id"], a);
        let last = drain(&rx2).pop().unwrap();
        assert_eq!((last["id"].as_u64(), last["cancelled"].as_bool()), (Some(b), Some(false)));
    }

    #[test]
    fn cancel_sets_the_flag_only_for_the_current_id() {
        let s = SearchState::default();
        let (id, flag) = s.begin();
        assert!(!s.cancel(id + 99));
        assert!(!flag.load(Ordering::SeqCst));
        assert!(s.cancel(id));
        assert!(flag.load(Ordering::SeqCst));
        s.finish(id);
        assert!(!s.cancel(id));
    }

    #[test]
    fn limit_marks_done_truncated() {
        let many = "needle\n".repeat(30);
        let r = rig(&[("a.md", many.as_str()), ("b.md", many.as_str())]);
        let (send, rx) = collecting();
        let o = SearchOptionsArg { limit_matches: Some(40), ..opts() };
        start_search(&r.vault, &r.index, &r.state, "needle", &o, send).unwrap();
        let last = drain(&rx).pop().unwrap();
        assert_eq!((last["truncated"].as_bool(), last["matches"].as_u64()), (Some(true), Some(40)));
    }

    #[test]
    fn no_vault_is_an_error() {
        let r = rig(&[]);
        let empty = VaultState::default();
        let (send, _rx) = collecting();
        let e = start_search(&empty, &r.index, &r.state, "x", &opts(), send).unwrap_err();
        assert_eq!(e.to_string(), "no vault is open");
    }

    #[test]
    fn empty_query_is_done_with_zero_results_and_no_scan() {
        let r = rig(&[("a.md", "needle")]);
        let (send, rx) = collecting();
        let id = start_search(&r.vault, &r.index, &r.state, "   ", &opts(), send).unwrap();
        let ev = drain(&rx);
        assert_eq!(ev.len(), 1);
        assert_eq!((ev[0]["id"].as_u64(), ev[0]["matches"].as_u64(), ev[0]["files"].as_u64()), (Some(id), Some(0), Some(0)));
    }

    #[test]
    fn invalid_regex_and_long_query_are_rejected_up_front() {
        let r = rig(&[("a.md", "x")]);
        let rx_opts = SearchOptionsArg { regex: true, ..opts() };
        let (s1, _r1) = collecting();
        assert_eq!(start_search(&r.vault, &r.index, &r.state, "(", &rx_opts, s1).unwrap_err().to_string(), "invalid argument: invalid regular expression");
        let (s2, _r2) = collecting();
        assert!(start_search(&r.vault, &r.index, &r.state, &"a".repeat(600), &opts(), s2).is_err());
    }

    #[test]
    fn tag_filter_uses_the_index_including_nested_tags() {
        let r = rig(&[("a.md", "needle #todo/later"), ("b.md", "needle #other"), ("c.md", "needle")]);
        let (send, rx) = collecting();
        start_search(&r.vault, &r.index, &r.state, "needle tag:#todo", &opts(), send).unwrap();
        let ev = drain(&rx);
        let paths: Vec<&str> = ev.iter().filter(|e| e["kind"] == "batch").flat_map(|e| e["results"].as_array().unwrap()).map(|f| f["path"].as_str().unwrap()).collect();
        assert_eq!(paths, ["a.md"]);
    }

    #[test]
    fn deny_listed_files_are_not_searched() {
        let r = rig(&[("ok.md", "secret"), (".env", "secret"), (".git/x.md", "secret")]);
        let (send, rx) = collecting();
        start_search(&r.vault, &r.index, &r.state, "secret", &opts(), send).unwrap();
        let last = drain(&rx).pop().unwrap();
        assert_eq!(last["files"], 1);
    }
}
