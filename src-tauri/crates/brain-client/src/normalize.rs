//! Result normalization (plan 04-16). Pure functions, no IO.
//!
//! Everything a brain returns is untrusted data (D-15, T-04-16-1/2): rows are mapped by field
//! alias, scrubbed of control and bidi characters, capped in size and count, and carry no
//! instruction semantics. A `uri` survives only when its scheme is http or https and it is never
//! followed by the app.

use crate::session::scrub_text;
use crate::types::ItemKind;
use rmcp::model::CallToolResult;
use serde_json::Value;

pub const MAX_ROWS: usize = 100;
pub const MAX_TITLE_CHARS: usize = 200;
pub const MAX_SNIPPET_CHARS: usize = 500;
pub const MAX_ID_CHARS: usize = 300;
pub const MAX_URI_CHARS: usize = 2000;
pub const MAX_PAGE_BYTES: usize = 256 * 1024;

const ARRAY_KEYS: &[&str] = &[
    "results", "items", "matches", "hits", "pages", "facts", "data", "rows", "records", "entries", "documents",
];
const ID_ALIASES: &[&str] = &["id", "slug", "path", "uri", "name"];
const TITLE_ALIASES: &[&str] = &["title", "name", "heading", "slug"];
const SNIPPET_ALIASES: &[&str] = &["snippet", "excerpt", "text", "content", "summary", "fact"];
const URI_ALIASES: &[&str] = &["uri", "url", "link"];
const SCORE_ALIASES: &[&str] = &["score", "similarity", "rank"];
const BODY_ALIASES: &[&str] = &["body", "content", "text", "compiled_truth", "markdown", "page"];

#[derive(Debug, Clone, PartialEq)]
pub struct RawRow {
    pub id: String,
    pub title: String,
    pub snippet: String,
    pub uri: Option<String>,
    pub score: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Normalized {
    pub rows: Vec<RawRow>,
    pub degraded: bool,
    pub is_error: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RawPage {
    pub title: String,
    pub body: String,
    pub uri: Option<String>,
    pub truncated: bool,
}

// ---- helpers --------------------------------------------------------------------------------

fn texts(r: &CallToolResult) -> Vec<String> {
    r.content.iter().filter_map(|c| c.as_text().map(|t| t.text.clone())).collect()
}

/// `[gbrain notice <code> kind=<kind>]` anywhere in the text.
fn has_notice(t: &str) -> bool {
    let mut rest = t;
    while let Some(i) = rest.find("[gbrain notice ") {
        let tail = &rest[i + "[gbrain notice ".len()..];
        if let Some(end) = tail.find(']') {
            if tail[..end].contains("kind=") {
                return true;
            }
        }
        rest = tail;
    }
    false
}

/// Removes every notice (and the rest of its line) from the text.
fn strip_notices(t: &str) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some(i) = rest.find("[gbrain notice ") {
        let tail = &rest[i..];
        match tail.find(']') {
            Some(end) if tail[..end].contains("kind=") => {
                out.push_str(&rest[..i]);
                // The notice's own message runs to the end of its line.
                let after = &tail[end + 1..];
                rest = after.find('\n').map_or("", |n| &after[n..]);
            }
            _ => {
                out.push_str(&rest[..i + 1]);
                rest = &rest[i + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A JSON object carrying both `code` and `fix` is a gbrain error/degraded advice object.
fn code_fix(v: &Value) -> bool {
    v.as_object().is_some_and(|o| o.contains_key("code") && o.contains_key("fix"))
}

fn as_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn pick(o: &serde_json::Map<String, Value>, aliases: &[&str]) -> Option<String> {
    aliases.iter().find_map(|a| o.get(*a).and_then(as_text)).filter(|s| !s.trim().is_empty())
}

fn pick_score(o: &serde_json::Map<String, Value>) -> Option<f64> {
    SCORE_ALIASES.iter().find_map(|a| o.get(*a).and_then(Value::as_f64)).filter(|f| f.is_finite())
}

/// http(s) only, bounded, no embedded credentials; anything else is dropped (never followed).
fn safe_uri(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > MAX_URI_CHARS || s.chars().any(|c| c.is_control()) {
        return None;
    }
    let u = url::Url::parse(s).ok()?;
    if !matches!(u.scheme(), "http" | "https") || !u.username().is_empty() || u.password().is_some() || u.host().is_none() {
        return None;
    }
    Some(u.to_string())
}

fn find_array(v: &Value) -> Option<&Vec<Value>> {
    match v {
        Value::Array(a) => Some(a),
        Value::Object(o) => ARRAY_KEYS
            .iter()
            .find_map(|k| o.get(*k).and_then(Value::as_array))
            .or_else(|| o.values().find_map(Value::as_array)),
        _ => None,
    }
}

fn map_row(v: &Value) -> Option<RawRow> {
    match v {
        Value::String(s) => {
            let (title, snippet) = split_plain(s);
            if title.is_empty() {
                return None;
            }
            Some(RawRow { id: scrub_text(&title, MAX_ID_CHARS, false), title, snippet, uri: None, score: None })
        }
        Value::Object(o) => {
            let title_raw = pick(o, TITLE_ALIASES);
            let id_raw = pick(o, ID_ALIASES).or_else(|| title_raw.clone())?;
            let id = scrub_text(&id_raw, MAX_ID_CHARS, false);
            if id.trim().is_empty() {
                return None;
            }
            let title = scrub_text(&title_raw.unwrap_or_else(|| id_raw.clone()), MAX_TITLE_CHARS, false);
            let snippet = scrub_text(&pick(o, SNIPPET_ALIASES).unwrap_or_default(), MAX_SNIPPET_CHARS, true);
            let uri = URI_ALIASES.iter().find_map(|a| o.get(*a).and_then(Value::as_str)).and_then(safe_uri);
            Some(RawRow { id, title, snippet, uri, score: pick_score(o) })
        }
        _ => None,
    }
}

fn rows_from_array(a: &[Value]) -> Vec<RawRow> {
    a.iter().filter_map(map_row).take(MAX_ROWS).collect()
}

/// Title = first line up to 80 chars, snippet = the remainder; both scrubbed.
fn split_plain(t: &str) -> (String, String) {
    let t = t.trim();
    let first_line_end = t.find('\n').unwrap_or(t.len());
    let first: String = t[..first_line_end].chars().take(80).collect();
    let consumed = first.len();
    let rest = t[consumed..].trim();
    (scrub_text(first.trim(), MAX_TITLE_CHARS, false), scrub_text(rest, MAX_SNIPPET_CHARS, true))
}

// ---- rows -----------------------------------------------------------------------------------

pub fn normalize_rows(result: &CallToolResult, _kind: ItemKind) -> Normalized {
    let blocks = texts(result);
    let mut out = Normalized { is_error: result.is_error.unwrap_or(false), ..Default::default() };
    out.degraded = blocks.iter().any(|t| has_notice(t));

    if let Some(sc) = &result.structured_content {
        if code_fix(sc) {
            out.degraded = true;
            return out;
        }
        if let Some(a) = find_array(sc) {
            out.rows = rows_from_array(a);
            return out;
        }
    }

    let mut plain: Vec<String> = Vec::new();
    for t in &blocks {
        let clean = strip_notices(t);
        let clean = clean.trim();
        if clean.is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(clean) {
            Ok(v) if code_fix(&v) => out.degraded = true,
            Ok(v) => {
                if let Some(a) = find_array(&v) {
                    out.rows.extend(rows_from_array(a));
                    out.rows.truncate(MAX_ROWS);
                } else if v.is_object() {
                    out.rows.extend(map_row(&v));
                } else {
                    plain.push(clean.to_string());
                }
            }
            Err(_) => plain.push(clean.to_string()),
        }
    }
    if out.rows.is_empty() && !plain.is_empty() {
        let (title, snippet) = split_plain(&plain.join("\n"));
        if !title.is_empty() {
            out.rows.push(RawRow { id: scrub_text(&title, MAX_ID_CHARS, false), title, snippet, uri: None, score: None });
        }
    }
    out
}

// ---- pages ----------------------------------------------------------------------------------

/// Scrubs and caps a body at `max` bytes (char boundary); the flag says it was cut.
pub fn cap_bytes(s: &str, max: usize) -> (String, bool) {
    let cleaned = scrub_text(s, usize::MAX, true);
    if cleaned.len() <= max {
        return (cleaned, false);
    }
    let mut end = max;
    while !cleaned.is_char_boundary(end) {
        end -= 1;
    }
    (cleaned[..end].to_string(), true)
}

pub fn normalize_page(result: &CallToolResult) -> RawPage {
    let blocks: Vec<String> = texts(result).iter().map(|t| strip_notices(t)).collect();
    let from_obj = |o: &serde_json::Map<String, Value>| -> Option<RawPage> {
        let body = pick(o, BODY_ALIASES)?;
        let (body, truncated) = cap_bytes(&body, MAX_PAGE_BYTES);
        Some(RawPage {
            title: scrub_text(&pick(o, TITLE_ALIASES).unwrap_or_default(), MAX_TITLE_CHARS, false),
            body,
            uri: URI_ALIASES.iter().find_map(|a| o.get(*a).and_then(Value::as_str)).and_then(safe_uri),
            truncated,
        })
    };
    if let Some(Value::Object(o)) = &result.structured_content {
        if let Some(p) = from_obj(o) {
            return p;
        }
    }
    for t in &blocks {
        if let Ok(Value::Object(o)) = serde_json::from_str::<Value>(t.trim()) {
            if let Some(p) = from_obj(&o) {
                return p;
            }
        }
    }
    let joined = blocks.iter().map(|t| t.trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
    let (body, truncated) = cap_bytes(&joined, MAX_PAGE_BYTES);
    RawPage { title: String::new(), body, uri: None, truncated }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn res(structured: Option<Value>, texts: &[&str], is_error: bool) -> CallToolResult {
        let content: Vec<Value> = texts.iter().map(|t| json!({"type":"text","text":t})).collect();
        let mut v = json!({"content": content, "isError": is_error});
        if let Some(s) = structured {
            v["structuredContent"] = s;
        }
        serde_json::from_value(v).unwrap()
    }

    fn rows(r: &CallToolResult) -> Vec<RawRow> {
        normalize_rows(r, ItemKind::Search).rows
    }

    #[test]
    fn structured_aliases_map() {
        let r = res(
            Some(json!({"results":[{"slug":"a/b","name":"Name","excerpt":"ex","url":"https://x.test/a","similarity":0.5}]})),
            &[],
            false,
        );
        let got = rows(&r);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "a/b");
        assert_eq!(got[0].title, "Name");
        assert_eq!(got[0].snippet, "ex");
        assert_eq!(got[0].uri.as_deref(), Some("https://x.test/a"));
        assert_eq!(got[0].score, Some(0.5));
    }

    #[test]
    fn top_level_array_and_other_keys() {
        for key in ["items", "matches", "hits", "pages", "facts", "data", "rows"] {
            let r = res(Some(json!({ key: [{"id":"1","title":"t","text":"s"}] })), &[], false);
            assert_eq!(rows(&r).len(), 1, "{key}");
        }
        let r = res(Some(json!([{"id":"1"},{"id":"2"}])), &[], false);
        assert_eq!(rows(&r).len(), 2);
    }

    #[test]
    fn unknown_array_key_falls_back_to_first_array() {
        let r = res(Some(json!({"server":"A","zzz":[{"id":"q","content":"c"}]})), &[], false);
        assert_eq!(rows(&r)[0].snippet, "c");
    }

    #[test]
    fn json_in_text_parsed() {
        let r = res(None, &[r#"{"results":[{"id":"x","title":"T","snippet":"S"}]}"#], false);
        let got = rows(&r);
        assert_eq!((got[0].id.as_str(), got[0].title.as_str(), got[0].snippet.as_str()), ("x", "T", "S"));
    }

    #[test]
    fn plain_text_single_row() {
        let long = "x".repeat(120);
        let r = res(None, &[&format!("{long}\nrest of it")], false);
        let got = rows(&r);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title.chars().count(), 80);
        assert!(got[0].snippet.contains("rest of it") || got[0].snippet.starts_with('x'));
    }

    #[test]
    fn plain_text_first_line_is_title() {
        let r = res(None, &["Heading line\nbody line"], false);
        let got = rows(&r);
        assert_eq!((got[0].title.as_str(), got[0].snippet.as_str()), ("Heading line", "body line"));
    }

    #[test]
    fn bidi_controls_removed() {
        let r = res(
            Some(json!({"results":[{"id":"a\u{202E}b","title":"t\u{2066}x\u{2069}\u{0007}y","snippet":"s\u{202A}n\nm\u{0085}"}]})),
            &[],
            false,
        );
        let got = rows(&r);
        assert_eq!(got[0].id, "ab");
        assert_eq!(got[0].title, "txy");
        assert_eq!(got[0].snippet, "sn\nm");
    }

    #[test]
    fn newline_removed_from_title_kept_in_snippet() {
        let r = res(Some(json!({"results":[{"id":"i","title":"a\nb","snippet":"a\tb\nc"}]})), &[], false);
        let got = rows(&r);
        assert_eq!(got[0].title, "ab");
        assert_eq!(got[0].snippet, "a\tb\nc");
    }

    #[test]
    fn field_caps_applied() {
        let big = "z".repeat(5000);
        let r = res(Some(json!({"results":[{"id":big,"title":big,"snippet":big}]})), &[], false);
        let got = rows(&r);
        assert_eq!(got[0].id.chars().count(), 300);
        assert_eq!(got[0].title.chars().count(), 200);
        assert_eq!(got[0].snippet.chars().count(), 500);
    }

    #[test]
    fn row_cap_100() {
        let many: Vec<Value> = (0..250).map(|i| json!({"id": i.to_string()})).collect();
        let r = res(Some(json!({ "results": many })), &[], false);
        assert_eq!(rows(&r).len(), 100);
    }

    #[test]
    fn non_http_uri_dropped() {
        for u in ["javascript:alert(1)", "file:///etc/passwd", "ftp://x.test/a", "data:text/html,x", "https://u:p@x.test/", "not a url"] {
            let r = res(Some(json!({"results":[{"id":"1","uri":u}]})), &[], false);
            let got = rows(&r);
            assert_eq!(got[0].uri, None, "{u}");
        }
        let r = res(Some(json!({"results":[{"id":"1","url":"http://x.test/p"}]})), &[], false);
        assert!(rows(&r)[0].uri.is_some());
    }

    #[test]
    fn rows_without_identity_skipped() {
        let r = res(Some(json!({"results":[{"snippet":"only"}, 5, null, {"id":"ok"}]})), &[], false);
        let got = rows(&r);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "ok");
    }

    #[test]
    fn degraded_notice_text_detected() {
        let r = res(None, &["[gbrain notice degraded_mode kind=degraded] results may be incomplete"], false);
        let n = normalize_rows(&r, ItemKind::Search);
        assert!(n.degraded);
        assert!(!n.is_error);
        assert!(n.rows.is_empty(), "notice text is not a result row");
    }

    #[test]
    fn degraded_notice_with_rows_keeps_rows() {
        let r = res(Some(json!({"rows":[{"id":"1"}]})), &["A: m", "[gbrain notice x kind=y] tail"], false);
        let n = normalize_rows(&r, ItemKind::Search);
        assert!(n.degraded);
        assert_eq!(n.rows.len(), 1);
    }

    #[test]
    fn degraded_json_code_fix_detected() {
        let r = res(None, &[r#"{"code":"index_cold","fix":{"next":"wait"}}"#], false);
        let n = normalize_rows(&r, ItemKind::Search);
        assert!(n.degraded);
        assert!(n.rows.is_empty());
        let r = res(Some(json!({"code":"c","fix":{}})), &[], false);
        assert!(normalize_rows(&r, ItemKind::Search).degraded);
    }

    #[test]
    fn is_error_flag() {
        let r = res(None, &["boom"], true);
        assert!(normalize_rows(&r, ItemKind::Search).is_error);
    }

    #[test]
    fn empty_result_stays_empty_not_degraded() {
        let r = res(None, &[], false);
        let n = normalize_rows(&r, ItemKind::Search);
        assert_eq!(n, Normalized::default());
        let r = res(Some(json!({"results":[]})), &[], false);
        let n = normalize_rows(&r, ItemKind::Search);
        assert!(n.rows.is_empty() && !n.degraded && !n.is_error);
    }

    #[test]
    fn bracket_text_without_kind_is_not_a_notice() {
        let r = res(None, &["see [gbrain notice board] for more"], false);
        assert!(!normalize_rows(&r, ItemKind::Search).degraded);
    }

    #[test]
    fn page_body_cap_and_truncation() {
        let big = "a".repeat(MAX_PAGE_BYTES + 100);
        let r = res(Some(json!({"title":"T","body":big,"url":"https://x.test/p"})), &[], false);
        let p = normalize_page(&r);
        assert!(p.truncated);
        assert_eq!(p.body.len(), MAX_PAGE_BYTES);
        assert_eq!(p.title, "T");
        assert_eq!(p.uri.as_deref(), Some("https://x.test/p"));
    }

    #[test]
    fn page_plain_text_and_scrub() {
        let r = res(None, &["hello\u{202E} world\nline2"], false);
        let p = normalize_page(&r);
        assert!(!p.truncated);
        assert_eq!(p.body, "hello world\nline2");
    }

    #[test]
    fn page_json_in_text() {
        let r = res(None, &[r#"{"title":"P","content":"body"}"#], false);
        let p = normalize_page(&r);
        assert_eq!((p.title.as_str(), p.body.as_str()), ("P", "body"));
    }
}
