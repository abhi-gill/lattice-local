use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use vault_fs::VaultRoot;
use vault_search::{parse_query, search, FileResult, SearchError, SearchOptions, Summary};

fn vault(files: &[(&str, &str)]) -> (TempDir, VaultRoot) {
    let d = tempfile::tempdir().unwrap();
    for (p, t) in files {
        let abs = d.path().join(p);
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        std::fs::write(abs, t).unwrap();
    }
    let root = VaultRoot::new(d.path()).unwrap();
    (d, root)
}

fn no_tags(_: &str, _: &str) -> bool {
    false
}

fn run_with(
    root: &VaultRoot,
    q: &str,
    opts: &SearchOptions,
    tags: &(dyn Fn(&str, &str) -> bool + Sync),
) -> Result<(Vec<FileResult>, Summary), SearchError> {
    let cancel = AtomicBool::new(false);
    let mut all = Vec::new();
    let s = search(root, &parse_query(q).unwrap(), opts, tags, &cancel, &mut |b| all.extend(b))?;
    Ok((all, s))
}

fn run(root: &VaultRoot, q: &str) -> Vec<FileResult> {
    run_with(root, q, &SearchOptions::default(), &no_tags).unwrap().0
}

fn paths(r: &[FileResult]) -> Vec<&str> {
    r.iter().map(|f| f.path.as_str()).collect()
}

#[test]
fn and_semantics_and_reported_lines() {
    let (_d, root) = vault(&[
        ("a.md", "alpha here\nnothing\nbeta there\n"),
        ("b.md", "alpha only\n"),
        ("c.md", "beta only\n"),
    ]);
    let r = run(&root, "alpha beta");
    assert_eq!(paths(&r), ["a.md"]);
    let lines: Vec<u64> = r[0].matches.iter().map(|m| m.line).collect();
    assert_eq!(lines, [1, 3]);
    assert_eq!(r[0].matches[0].preview, "alpha here");
}

#[test]
fn negation_excludes_files() {
    let (_d, root) = vault(&[("a.md", "alpha qux"), ("b.md", "alpha plain")]);
    assert_eq!(paths(&run(&root, "alpha -qux")), ["b.md"]);
}

#[test]
fn phrase_requires_adjacent_words() {
    let (_d, root) = vault(&[("a.md", "foo bar baz"), ("b.md", "foo   bar")]);
    assert_eq!(paths(&run(&root, "\"foo bar\"")), ["a.md"]);
}

#[test]
fn path_file_and_tag_filters() {
    let (_d, root) = vault(&[
        ("Notes/alpha.md", "needle"),
        ("Notes/beta.md", "needle"),
        ("Other/alpha.md", "needle"),
    ]);
    assert_eq!(paths(&run(&root, "needle path:notes")), ["Notes/alpha.md", "Notes/beta.md"]);
    assert_eq!(paths(&run(&root, "needle file:ALPHA")), ["Notes/alpha.md", "Other/alpha.md"]);
    let tags = |p: &str, t: &str| p == "Other/alpha.md" && t == "todo";
    let (r, _) = run_with(&root, "needle tag:#todo", &SearchOptions::default(), &tags).unwrap();
    assert_eq!(paths(&r), ["Other/alpha.md"]);
}

#[test]
fn case_toggle_defaults_insensitive_without_smart_case() {
    let (_d, root) = vault(&[("a.md", "Hello World")]);
    assert_eq!(paths(&run(&root, "hello")), ["a.md"]);
    assert_eq!(paths(&run(&root, "Hello")), ["a.md"]);
    let cs = SearchOptions { match_case: true, ..Default::default() };
    assert!(run_with(&root, "hello", &cs, &no_tags).unwrap().0.is_empty());
    assert_eq!(paths(&run_with(&root, "Hello", &cs, &no_tags).unwrap().0), ["a.md"]);
}

#[test]
fn regex_option_and_slash_terms() {
    let (_d, root) = vault(&[("a.md", "cat7"), ("b.md", "cat.")]);
    assert_eq!(paths(&run(&root, "/cat[0-9]/")), ["a.md"]);
    let rx = SearchOptions { regex: true, ..Default::default() };
    assert_eq!(paths(&run_with(&root, "cat\\d", &rx, &no_tags).unwrap().0), ["a.md"]);
    // Without the regex toggle the same text is literal.
    assert!(run(&root, "cat\\d").is_empty());
}

#[test]
fn invalid_regex_is_an_error_not_a_panic() {
    let (_d, root) = vault(&[("a.md", "x")]);
    let rx = SearchOptions { regex: true, ..Default::default() };
    assert!(matches!(run_with(&root, "(", &rx, &no_tags), Err(SearchError::InvalidRegex)));
    assert!(matches!(run_with(&root, "/(/", &SearchOptions::default(), &no_tags), Err(SearchError::InvalidRegex)));
    // Oversized program is rejected by size_limit rather than exhausting memory.
    assert!(matches!(run_with(&root, "/(((a{100}){100}){100}){100}/", &SearchOptions::default(), &no_tags), Err(SearchError::InvalidRegex)));
}

#[test]
fn redos_shape_completes_within_budget() {
    let line = format!("{}!", "a".repeat(100_000));
    let (_d, root) = vault(&[("a.md", line.as_str())]);
    let t = Instant::now();
    let r = run(&root, "/(a+)+$/");
    assert!(t.elapsed() < Duration::from_secs(2), "took {:?}", t.elapsed());
    assert!(r.is_empty());
}

#[test]
fn binary_and_oversized_files_are_skipped() {
    let big = format!("needle {}", "x".repeat(5 * 1024 * 1024));
    let (d, root) = vault(&[("ok.md", "needle"), ("big.md", big.as_str())]);
    std::fs::write(d.path().join("bin.md"), b"needle\0\x01\x02").unwrap();
    std::fs::write(d.path().join("bad.md"), b"needle \xff\xfe").unwrap();
    assert_eq!(paths(&run(&root, "needle")), ["ok.md"]);
}

#[test]
fn deny_listed_and_dot_paths_are_never_searched() {
    let (_d, root) = vault(&[
        ("ok.md", "secret"),
        (".env.md", "secret"),
        (".git/note.md", "secret"),
        (".hidden/x.md", "secret"),
        ("sub/.env/x.md", "secret"),
        (".obsidian/n.md", "secret"),
    ]);
    assert_eq!(paths(&run(&root, "secret")), ["ok.md"]);
}

#[test]
fn obsidian_ignore_filters_exclude_files() {
    let (_d, root) = vault(&[
        (".obsidian/app.json", r#"{"userIgnoreFilters":["Templates/","/draft\\d\\.md$/"]}"#),
        ("Templates/t.md", "needle"),
        ("draft1.md", "needle"),
        ("keep.md", "needle"),
    ]);
    assert_eq!(paths(&run(&root, "needle")), ["keep.md"]);
}

#[test]
fn caps_per_file_and_total_with_truncated_flag() {
    let many = "needle\n".repeat(200);
    let files: Vec<(String, String)> = (0..10).map(|i| (format!("f{i}.md"), many.clone())).collect();
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let (_d, root) = vault(&refs);
    let (r, s) = run_with(&root, "needle", &SearchOptions::default(), &no_tags).unwrap();
    assert!(r.iter().all(|f| f.matches.len() == 50));
    assert!(!s.truncated);
    let lim = SearchOptions { limit_matches: 120, ..Default::default() };
    let (r, s) = run_with(&root, "needle", &lim, &no_tags).unwrap();
    assert_eq!(s.matches, 120);
    assert_eq!(r.iter().map(|f| f.matches.len()).sum::<usize>(), 120);
    assert!(s.truncated);
}

#[test]
fn preview_is_capped_on_char_boundary_and_keeps_match_visible() {
    let line = format!("{}NEEDLE{}", "é".repeat(400), "日".repeat(400));
    let (_d, root) = vault(&[("a.md", line.as_str())]);
    let r = run(&root, "needle");
    let m = &r[0].matches[0];
    assert!(m.preview.chars().count() <= 200);
    let u: Vec<u16> = m.preview.encode_utf16().collect();
    assert_eq!(String::from_utf16(&u[m.col as usize..(m.col + m.len) as usize]).unwrap().to_lowercase(), "needle");
}

#[test]
fn crlf_files_match_line_anchors() {
    let (_d, root) = vault(&[("a.md", "first\r\nend$\r\nlast")]);
    let r = run(&root, "/^first$/");
    assert_eq!(paths(&r), ["a.md"]);
    assert_eq!(r[0].matches[0].preview, "first");
}

#[test]
fn cancel_mid_run_stops_promptly() {
    let files: Vec<(String, String)> = (0..2000).map(|i| (format!("n{i:04}.md"), "needle text".to_string())).collect();
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let (_d, root) = vault(&refs);
    let cancel = AtomicBool::new(false);
    let mut got = 0usize;
    let t = Instant::now();
    let s = search(&root, &parse_query("needle").unwrap(), &SearchOptions::default(), &no_tags, &cancel, &mut |b| {
        got += b.len();
        cancel.store(true, Ordering::Relaxed);
    })
    .unwrap();
    assert!(t.elapsed() < Duration::from_millis(500), "took {:?}", t.elapsed());
    assert!(s.cancelled && !s.truncated);
    assert!(got < 2000);
}

#[test]
fn results_are_ordered_and_batched() {
    let files: Vec<(String, String)> = (0..100).map(|i| (format!("n{i:03}.md"), "needle".to_string())).collect();
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let (_d, root) = vault(&refs);
    let cancel = AtomicBool::new(false);
    let mut batches: Vec<Vec<FileResult>> = Vec::new();
    search(&root, &parse_query("needle").unwrap(), &SearchOptions::default(), &no_tags, &cancel, &mut |b| batches.push(b)).unwrap();
    assert!(batches.len() > 1);
    let flat: Vec<String> = batches.iter().flatten().map(|f| f.path.clone()).collect();
    let mut sorted = flat.clone();
    sorted.sort();
    assert_eq!(flat, sorted);
    assert_eq!(flat.len(), 100);
}

#[test]
fn empty_or_filter_only_query_matches_nothing() {
    let (_d, root) = vault(&[("a.md", "x")]);
    assert!(run(&root, "").is_empty());
    assert!(run(&root, "path:a").is_empty());
}

/// Phase 1 gate budget (plan 01-27): a full-vault search over 5,000 notes stays interactive.
/// Logs counts and timings only.
#[test]
fn search_5000_notes_within_budget() {
    const SEARCH_5K_BUDGET_MS: u128 = 3_000;
    let files: Vec<(String, String)> = (0..5000)
        .map(|i| (format!("f{}/n{i:04}.md", i % 20), format!("# Note {i}\n\nsome filler text {i} with the needle{} word\n", i % 50)))
        .collect();
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let (_d, root) = vault(&refs);
    let t = Instant::now();
    let r = run(&root, "needle7 filler");
    let ms = t.elapsed().as_millis();
    println!("perf: search 5000 notes = {ms} ms (budget {SEARCH_5K_BUDGET_MS}), files={}", r.len());
    assert_eq!(r.len(), 100);
    assert!(ms < SEARCH_5K_BUDGET_MS, "search took {ms} ms");
}

/// Real-vault search (pinned clone): finishes within budget and never writes. Counts only.
#[test]
fn real_vault_search_within_budget() {
    const REAL_SEARCH_BUDGET_MS: u128 = 500;
    let Ok(dir) = std::env::var("LATTICE_FIXTURE_VAULT") else {
        println!("partial: real vault skipped (LATTICE_FIXTURE_VAULT unset)");
        return;
    };
    let root = VaultRoot::new(std::path::Path::new(&dir)).unwrap();
    let t = Instant::now();
    let r = run(&root, "the");
    let ms = t.elapsed().as_millis();
    println!("perf: search real vault = {ms} ms (budget {REAL_SEARCH_BUDGET_MS}), files={}", r.len());
    assert!(ms < REAL_SEARCH_BUDGET_MS, "search took {ms} ms");
}
