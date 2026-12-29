//! Parallel grep engine. Candidates come from `vault_fs::tree` (dot-folders and the deny-list never
//! appear), are scanned in ordered chunks with rayon, and results stream out in bounded batches.

use crate::ignore::IgnoreFilters;
use crate::query::{Query, Term};
use grep_matcher::Matcher;
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkMatch};
use rayon::prelude::*;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use vault_fs::{check_allowed, check_allowed_resolved, Access, EntryKind, VaultPath, VaultRoot};

pub const DEFAULT_LIMIT_MATCHES: usize = 5_000;
pub const MAX_MATCHES_PER_FILE: usize = 50;
pub const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
pub const PREVIEW_CHARS: usize = 200;
/// Hard cap on `on_batch` invocations per run (the command adds one `done` event on top).
pub const MAX_BATCH_EVENTS: usize = 399;
const LEAD_CHARS: usize = 40;
const BATCH_FILES: usize = 25;
const BATCH_INTERVAL: Duration = Duration::from_millis(50);
const CHUNK_FILES: usize = 32;
const REGEX_SIZE_LIMIT: usize = 10_000_000;

#[derive(Debug, Clone)]
pub struct SearchOptions {
    pub match_case: bool,
    pub regex: bool,
    pub limit_matches: usize,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self { match_case: false, regex: false, limit_matches: DEFAULT_LIMIT_MATCHES }
    }
}

/// `col`/`len` are UTF-16 code units relative to `preview`, so the webview can highlight directly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Match {
    pub line: u64,
    pub col: u32,
    pub len: u32,
    pub preview: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileResult {
    pub path: String,
    pub matches: Vec<Match>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    /// Files that contributed at least one match.
    pub files: usize,
    pub matches: usize,
    /// The match limit stopped the run early.
    pub truncated: bool,
    pub cancelled: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error("invalid regular expression")]
    InvalidRegex,
    #[error("vault: {0}")]
    Vault(#[from] vault_fs::VaultError),
}

struct Compiled {
    positive: Vec<RegexMatcher>,
    negated: Vec<RegexMatcher>,
    combined: RegexMatcher,
}

fn build(pattern: &str, match_case: bool) -> Result<RegexMatcher, SearchError> {
    RegexMatcherBuilder::new()
        .case_insensitive(!match_case)
        .multi_line(true)
        .crlf(true)
        .line_terminator(Some(b'\n'))
        .size_limit(REGEX_SIZE_LIMIT)
        .dfa_size_limit(REGEX_SIZE_LIMIT)
        .build(pattern)
        .map_err(|_| SearchError::InvalidRegex)
}

fn pattern_of(t: &Term, regex_mode: bool) -> String {
    match t {
        Term::Plain(s) if regex_mode => s.clone(),
        Term::Plain(s) | Term::Phrase(s) => regex::escape(s),
        Term::Regex(s) => s.clone(),
    }
}

impl Compiled {
    fn new(q: &Query, o: &SearchOptions) -> Result<Self, SearchError> {
        let pats: Vec<String> = q.terms.iter().map(|t| pattern_of(t, o.regex)).collect();
        let positive = pats.iter().map(|p| build(p, o.match_case)).collect::<Result<Vec<_>, _>>()?;
        let negated = q
            .negated
            .iter()
            .map(|n| build(&pattern_of(&Term::Plain(n.clone()), o.regex), o.match_case))
            .collect::<Result<Vec<_>, _>>()?;
        let combined = build(&pats.iter().map(|p| format!("(?:{p})")).collect::<Vec<_>>().join("|"), o.match_case)?;
        Ok(Self { positive, negated, combined })
    }
}

fn utf16_len(s: &str) -> u32 {
    s.chars().map(|c| c.len_utf16() as u32).sum()
}

/// Preview of at most `PREVIEW_CHARS` chars on char boundaries, keeping the match in view.
fn preview(line: &str, start: usize, end: usize) -> (String, u32, u32) {
    let (ws, we) = if line.chars().take(PREVIEW_CHARS + 1).count() <= PREVIEW_CHARS {
        (0, line.len())
    } else {
        let lead: usize = line[..start].chars().rev().take(LEAD_CHARS).map(char::len_utf8).sum();
        let ws = start - lead;
        let we = line[ws..].char_indices().nth(PREVIEW_CHARS).map_or(line.len(), |(i, _)| ws + i);
        (ws, we)
    };
    let me = end.min(we).max(start.min(we));
    let s = start.min(we);
    (line[ws..we].to_string(), utf16_len(&line[ws..s]), utf16_len(&line[s..me]))
}

struct Collect<'a> {
    matcher: &'a RegexMatcher,
    cancel: &'a AtomicBool,
    out: Vec<Match>,
}

impl Sink for Collect<'_> {
    type Error = std::io::Error;

    fn matched(&mut self, _: &Searcher, m: &SinkMatch<'_>) -> Result<bool, Self::Error> {
        if self.cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let mut line = m.bytes();
        while let [rest @ .., b'\n' | b'\r'] = line {
            line = rest;
        }
        let Ok(text) = std::str::from_utf8(line) else { return Ok(true) };
        let (s, e) = match self.matcher.find(line) {
            Ok(Some(mat)) => (mat.start(), mat.end()),
            _ => (0, 0),
        };
        let (p, col, len) = preview(text, s, e);
        self.out.push(Match { line: m.line_number().unwrap_or(0), col, len, preview: p });
        Ok(self.out.len() < MAX_MATCHES_PER_FILE)
    }
}

fn scan_file(root: &VaultRoot, rel: &str, c: &Compiled, cancel: &AtomicBool) -> Option<FileResult> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let vp = VaultPath::parse(rel).ok()?;
    check_allowed(&vp, Access::Read).ok()?;
    let abs = root.resolve(&vp).ok()?;
    check_allowed_resolved(root, &abs, Access::Read).ok()?;
    let bytes = std::fs::read(&abs).ok()?;
    if bytes.len() as u64 > MAX_FILE_BYTES || bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
        return None;
    }
    for m in &c.positive {
        if !m.is_match(&bytes).ok()? {
            return None;
        }
    }
    for m in &c.negated {
        if m.is_match(&bytes).ok()? {
            return None;
        }
    }
    let mut searcher = SearcherBuilder::new().binary_detection(BinaryDetection::quit(0)).line_number(true).build();
    let mut sink = Collect { matcher: &c.combined, cancel, out: Vec::new() };
    searcher.search_slice(&c.combined, &bytes, &mut sink).ok()?;
    if sink.out.is_empty() || cancel.load(Ordering::Relaxed) {
        return None;
    }
    Some(FileResult { path: rel.to_string(), matches: sink.out })
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn candidates(
    root: &VaultRoot,
    q: &Query,
    tag_pred: &(dyn Fn(&str, &str) -> bool + Sync),
) -> Result<Vec<String>, SearchError> {
    let ignore = IgnoreFilters::load(root);
    let mut out: Vec<String> = vault_fs::tree(root)?
        .into_iter()
        .filter(|e| !e.is_dir && e.kind == EntryKind::Md && e.size <= MAX_FILE_BYTES)
        .map(|e| e.path)
        .filter(|p| !ignore.is_ignored(p))
        .filter(|p| {
            let lp = p.to_lowercase();
            let ln = file_name(&lp).to_string();
            q.path.iter().all(|f| lp.contains(f.as_str()))
                && q.file.iter().all(|f| ln.contains(f.as_str()))
                && q.tags.iter().all(|t| tag_pred(p, t))
        })
        .collect();
    out.sort();
    Ok(out)
}

/// Compile the query's patterns without scanning; surfaces `InvalidRegex` up front.
pub fn validate(query: &Query, opts: &SearchOptions) -> Result<(), SearchError> {
    if query.terms.is_empty() {
        return Ok(());
    }
    Compiled::new(query, opts).map(|_| ())
}

/// Run a search. Results are ordered by path; `on_batch` receives at most 25 files / 50 ms worth of
/// results at a time and is called at most `MAX_BATCH_EVENTS` times. `tag_pred(path, tag)` answers
/// `tag:` filters (tag is lowercase, without `#`). Queries without a positive term match nothing.
pub fn search(
    root: &VaultRoot,
    query: &Query,
    opts: &SearchOptions,
    tag_pred: &(dyn Fn(&str, &str) -> bool + Sync),
    cancel: &AtomicBool,
    on_batch: &mut dyn FnMut(Vec<FileResult>),
) -> Result<Summary, SearchError> {
    let mut sum = Summary::default();
    if query.terms.is_empty() {
        return Ok(sum);
    }
    let compiled = Compiled::new(query, opts)?;
    let cands = candidates(root, query, tag_pred)?;
    let limit = opts.limit_matches;
    let mut pending: Vec<FileResult> = Vec::new();
    let mut sent = 0usize;
    let mut last = Instant::now();
    let chunks = cands.chunks(CHUNK_FILES).count();
    for (i, chunk) in cands.chunks(CHUNK_FILES).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            sum.cancelled = true;
            break;
        }
        let results: Vec<Option<FileResult>> =
            chunk.par_iter().map(|p| scan_file(root, p, &compiled, cancel)).collect();
        if cancel.load(Ordering::Relaxed) {
            sum.cancelled = true;
            break;
        }
        let mut dropped = false;
        for mut r in results.into_iter().flatten() {
            let room = limit.saturating_sub(sum.matches);
            if r.matches.len() > room {
                r.matches.truncate(room);
                dropped = true;
            }
            if r.matches.is_empty() {
                break;
            }
            sum.matches += r.matches.len();
            sum.files += 1;
            pending.push(r);
        }
        if dropped || (sum.matches >= limit && i + 1 < chunks) {
            sum.truncated = true;
        }
        if sent + 1 < MAX_BATCH_EVENTS && (pending.len() >= BATCH_FILES || (!pending.is_empty() && last.elapsed() >= BATCH_INTERVAL)) {
            on_batch(std::mem::take(&mut pending));
            sent += 1;
            last = Instant::now();
        }
        if sum.truncated {
            break;
        }
    }
    if !pending.is_empty() && !sum.cancelled {
        on_batch(pending);
    }
    Ok(sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_line_is_untouched() {
        let (p, c, l) = preview("héllo wörld", 7, 13);
        assert_eq!((p.as_str(), c, l), ("héllo wörld", 6, 5));
    }

    #[test]
    fn long_multibyte_line_truncates_on_char_boundary_and_keeps_match() {
        let line = format!("{}NEEDLE{}", "é".repeat(500), "ü".repeat(500));
        let start = line.find("NEEDLE").unwrap();
        let (p, c, l) = preview(&line, start, start + 6);
        assert!(p.chars().count() <= PREVIEW_CHARS);
        let units: Vec<u16> = p.encode_utf16().collect();
        let got = String::from_utf16(&units[c as usize..(c + l) as usize]).unwrap();
        assert_eq!(got, "NEEDLE");
    }
}
