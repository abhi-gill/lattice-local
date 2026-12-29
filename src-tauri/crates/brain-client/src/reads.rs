//! Single-brain read engine (plan 04-16): slot resolution -> argument adapter -> call ->
//! normalization -> cache write-through, with a stale fallback when the brain is unreachable.
//!
//! This is the only place that composes those steps for reads; later plans (pages, skills,
//! fan-out) reuse its helpers. Queries and result content are never logged (counts only), and
//! errors are static `BrainError` values.
//!
//! Pages (BRAIN-08) and skills (BRAIN-09, plan 04-18) live here too. They are served from the
//! brain's discovered slot resolution: a mapped tool, or MCP resources / prompts when no tool
//! exists. The skill functions (`list_skills`, `get_skill`) are DISPLAY-ONLY: a skill body is
//! returned to the UI as text and is never executed, run, or sent to any brain; `prompts/get`
//! is called without arguments. Page ids / uris and skill ids come from the webview, are
//! validated here, and are only ever sent to the one brain this call is bound to.

use crate::caps::{AdapterRole, ArgAdapter};
use crate::config::{BrainConfig, LocalScope};
use crate::error::BrainError;
use crate::normalize::{cap_bytes, normalize_page, normalize_rows, RawRow, MAX_PAGE_BYTES, MAX_ROWS, MAX_TITLE_CHARS};
use crate::session::{scrub_text, BrainSession};
use crate::store::{cache_key, BrainStore};
use crate::types::{
    BrainItem, BrainPage, BrainSkill, CapabilityProfile, ItemKind, PageRef, PagesPage, Slot, SlotSource, ToolInfo,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Map, Value};
use std::time::Duration;

pub const MAX_QUERY_CHARS: usize = 2000;
pub const MAX_LIMIT: u32 = 50;
/// Search and recall results stay fresh for 24 h; expired entries are still served stale offline.
pub const READ_TTL_S: i64 = 24 * 60 * 60;
const READ_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq)]
pub struct ReadOutcome {
    pub items: Vec<BrainItem>,
    pub stale: bool,
    pub degraded: bool,
}

/// Which cache namespace and item kind a read slot uses.
fn slot_parts(slot: Slot) -> Result<(&'static str, AdapterRole, ItemKind), BrainError> {
    match slot {
        Slot::Search => Ok(("search", AdapterRole::Search, ItemKind::Search)),
        Slot::Recall => Ok(("recall", AdapterRole::Recall, ItemKind::Fact)),
        _ => Err(BrainError::Invalid("not a search slot")),
    }
}

pub fn validate_query(q: &str) -> Result<(), BrainError> {
    let n = q.chars().count();
    if n == 0 || n > MAX_QUERY_CHARS || q.chars().any(char::is_control) || q.trim().is_empty() {
        return Err(BrainError::Invalid("invalid query"));
    }
    Ok(())
}

/// Local read-scope gate. Runs before any network use.
pub fn require_read_scope(cfg: &BrainConfig) -> Result<(), BrainError> {
    if cfg.scopes.contains(&LocalScope::Read) {
        Ok(())
    } else {
        Err(BrainError::Scope)
    }
}

/// The tool this brain currently maps to `slot`. A slot without a tool (none or a resource /
/// prompt fallback) cannot be searched. Reads may use an unconfirmed (suggested) mapping: read
/// heuristics never pick a tool whose name looks like a write.
pub fn resolve_tool(profile: &CapabilityProfile, slot: Slot) -> Result<&ToolInfo, BrainError> {
    let name = profile
        .slots
        .iter()
        .find(|r| r.slot == slot)
        .and_then(|r| r.tool.as_deref())
        .ok_or(BrainError::Invalid("slot not mapped"))?;
    profile.tools.iter().find(|t| t.name == name).ok_or(BrainError::Invalid("slot tool missing"))
}

fn to_items(cfg: &BrainConfig, rows: Vec<RawRow>, kind: ItemKind, stale: bool, degraded: bool) -> Vec<BrainItem> {
    rows.into_iter()
        .enumerate()
        .map(|(i, r)| BrainItem {
            brain_id: cfg.id.clone(),
            brain_name: cfg.name.clone(),
            id: r.id,
            title: r.title,
            snippet: r.snippet,
            uri: r.uri,
            score: r.score,
            rank: i as u32 + 1,
            kind,
            stale,
            degraded,
        })
        .collect()
}

/// Cached rows re-attributed to the current config and flagged stale.
fn serve_stale(cfg: &BrainConfig, store: &BrainStore, key: &str, now: i64) -> Result<ReadOutcome, BrainError> {
    let hit = store.cache_get(key, now).map_err(|_| BrainError::Offline)?.ok_or(BrainError::Offline)?;
    let mut items: Vec<BrainItem> = serde_json::from_slice(&hit.value).map_err(|_| BrainError::Offline)?;
    for it in &mut items {
        it.brain_id = cfg.id.clone();
        it.brain_name = cfg.name.clone();
        it.stale = true;
        it.degraded = false;
    }
    tracing::debug!(rows = items.len(), "served stale cache");
    Ok(ReadOutcome { items, stale: true, degraded: false })
}

#[allow(clippy::too_many_arguments)]
pub async fn read_one(
    cfg: &BrainConfig,
    profile: &CapabilityProfile,
    session: Option<&BrainSession>,
    store: &BrainStore,
    slot: Slot,
    query: &str,
    limit: u32,
    now: i64,
) -> Result<ReadOutcome, BrainError> {
    require_read_scope(cfg)?;
    let (cache_slot, role, kind) = slot_parts(slot)?;
    validate_query(query)?;
    let limit = limit.clamp(1, MAX_LIMIT);
    debug_assert!(
        store
            .with_conn(|c| c.query_row("SELECT brain_id FROM meta", [], |r| r.get::<_, String>(0)))
            .map(|id| id == cfg.id.as_str())
            .unwrap_or(false),
        "store belongs to a different brain"
    );
    let tool = resolve_tool(profile, slot)?;
    let adapter = ArgAdapter::for_tool(tool, role)?;
    let mut logical = Map::new();
    logical.insert("query".into(), Value::String(query.to_string()));
    logical.insert("limit".into(), json!(limit));
    let args = adapter.adapt(&logical)?;
    let key = cache_key(cache_slot, &json!({"query": query, "limit": limit}));

    let Some(session) = session else {
        return serve_stale(cfg, store, &key, now);
    };
    let called = match tokio::time::timeout(READ_TIMEOUT, session.call_tool(&tool.name, Some(args))).await {
        Err(_) => Err(BrainError::Offline),
        Ok(r) => r,
    };
    let result = match called {
        Ok(r) => r,
        // Offline falls back to the cache; AuthRequired (and everything else) is never masked.
        Err(BrainError::Offline) => return serve_stale(cfg, store, &key, now),
        Err(e) => return Err(e),
    };

    let n = normalize_rows(&result, kind);
    if n.is_error {
        return Err(BrainError::Invalid("tool_error"));
    }
    let items = to_items(cfg, n.rows, kind, false, n.degraded);
    if !n.degraded {
        if let Ok(bytes) = serde_json::to_vec(&items) {
            let _ = store.cache_put(&key, cache_slot, &bytes, Some(READ_TTL_S), true);
        }
    }
    tracing::debug!(rows = items.len(), degraded = n.degraded, "read finished");
    Ok(ReadOutcome { items, stale: false, degraded: n.degraded })
}

// ---- pages and skills (plan 04-18) -----------------------------------------------------------

/// Page and skill lists / bodies stay fresh for 1 h; expired entries are still served stale offline.
pub const PAGES_TTL_S: i64 = 60 * 60;
pub const MAX_ID_INPUT_CHARS: usize = 2048;
pub const PAGES_PAGE_SIZE: u32 = 50;

/// Where a slot is served from.
enum Source<'a> {
    Tool(&'a ToolInfo),
    Resources,
    Prompts,
}

fn source_for<'a>(profile: &'a CapabilityProfile, slot: Slot) -> Result<Source<'a>, BrainError> {
    let res = profile.slots.iter().find(|r| r.slot == slot).ok_or(BrainError::Invalid("slot not mapped"))?;
    match (res.source, res.tool.as_deref()) {
        (SlotSource::ResourceFallback, None) => Ok(Source::Resources),
        (SlotSource::PromptFallback, None) => Ok(Source::Prompts),
        (SlotSource::None, _) | (_, None) => Err(BrainError::Invalid("slot not mapped")),
        (_, Some(_)) => Ok(Source::Tool(resolve_tool(profile, slot)?)),
    }
}

/// An id / uri / cursor from the webview or a brain: 1..=2048 chars, no control characters.
pub fn validate_opaque(s: &str) -> Result<(), BrainError> {
    let n = s.chars().count();
    if n == 0 || n > MAX_ID_INPUT_CHARS || s.chars().any(char::is_control) {
        return Err(BrainError::Invalid("invalid id"));
    }
    Ok(())
}

fn cache_read<T: DeserializeOwned>(store: &BrainStore, key: &str, now: i64) -> Result<T, BrainError> {
    let hit = store.cache_get(key, now).map_err(|_| BrainError::Offline)?.ok_or(BrainError::Offline)?;
    serde_json::from_slice(&hit.value).map_err(|_| BrainError::Offline)
}

fn cache_write<T: serde::Serialize>(store: &BrainStore, key: &str, kind: &str, v: &T) {
    if let Ok(bytes) = serde_json::to_vec(v) {
        let _ = store.cache_put(key, kind, &bytes, Some(PAGES_TTL_S), true);
    }
}

/// Offline (including a hung call) becomes `None` so the caller can serve the cache; every other
/// error, AuthRequired included, propagates.
fn or_offline<T>(r: Result<T, BrainError>) -> Result<Option<T>, BrainError> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(BrainError::Offline) => Ok(None),
        Err(e) => Err(e),
    }
}

async fn timed<T>(f: impl std::future::Future<Output = Result<T, BrainError>>) -> Result<T, BrainError> {
    tokio::time::timeout(READ_TIMEOUT, f).await.unwrap_or(Err(BrainError::Offline))
}

/// `next cursor` a list tool returned, if any (structured content or JSON text).
fn next_cursor_of(result: &rmcp::model::CallToolResult) -> Option<String> {
    const KEYS: &[&str] = &["next_cursor", "nextCursor", "cursor"];
    let from = |v: &Value| KEYS.iter().find_map(|k| v.get(*k).and_then(Value::as_str)).map(str::to_string);
    let found = result
        .structured_content
        .as_ref()
        .and_then(from)
        .or_else(|| {
            result.content.iter().filter_map(|c| c.as_text()).find_map(|t| {
                serde_json::from_str::<Value>(t.text.trim()).ok().and_then(|v| from(&v))
            })
        })?;
    validate_opaque(&found).ok().map(|_| found)
}

#[allow(clippy::too_many_arguments)]
pub async fn list_pages(
    cfg: &BrainConfig,
    profile: &CapabilityProfile,
    session: Option<&BrainSession>,
    store: &BrainStore,
    cursor: Option<&str>,
    now: i64,
) -> Result<PagesPage, BrainError> {
    require_read_scope(cfg)?;
    if let Some(c) = cursor {
        validate_opaque(c)?;
    }
    let source = source_for(profile, Slot::ListPages)?;
    let adapter = match &source {
        Source::Tool(t) => Some(ArgAdapter::for_tool(t, AdapterRole::ListPages)?),
        Source::Resources => None,
        Source::Prompts => return Err(BrainError::Invalid("slot not mapped")),
    };
    let key = cache_key("pages", &json!({"cursor": cursor}));
    let stale = || -> Result<PagesPage, BrainError> {
        let mut p: PagesPage = cache_read(store, &key, now)?;
        p.stale = true;
        Ok(p)
    };
    let Some(session) = session else { return stale() };

    let live = match (&source, &adapter) {
        (Source::Tool(t), Some(a)) => {
            let mut logical = Map::new();
            logical.insert("limit".into(), json!(PAGES_PAGE_SIZE));
            if let Some(c) = cursor {
                logical.insert("cursor".into(), Value::String(c.to_string()));
            }
            let args = a.adapt(&logical)?;
            timed(session.call_tool(&t.name, Some(args))).await.and_then(|r| {
                let n = normalize_rows(&r, ItemKind::Page);
                if n.is_error {
                    return Err(BrainError::Invalid("tool_error"));
                }
                let items = n
                    .rows
                    .into_iter()
                    .map(|r| PageRef { id: r.id, title: r.title, uri: r.uri })
                    .collect::<Vec<_>>();
                Ok((PagesPage { items, next_cursor: next_cursor_of(&r), stale: false }, n.degraded))
            })
        }
        _ => timed(session.list_resources_page(cursor.map(str::to_string))).await.map(|(rs, next)| {
            let items = rs
                .into_iter()
                .take(MAX_ROWS)
                .map(|r| PageRef {
                    title: if r.name.trim().is_empty() { scrub_text(&r.uri, MAX_TITLE_CHARS, false) } else { scrub_text(&r.name, MAX_TITLE_CHARS, false) },
                    id: r.uri,
                    uri: None,
                })
                .collect();
            (PagesPage { items, next_cursor: next.filter(|c| validate_opaque(c).is_ok()), stale: false }, false)
        }),
    };
    match or_offline(live)? {
        None => stale(),
        Some((page, degraded)) => {
            if !degraded {
                cache_write(store, &key, "pages", &page);
            }
            Ok(page)
        }
    }
}

pub async fn get_page(
    cfg: &BrainConfig,
    profile: &CapabilityProfile,
    session: Option<&BrainSession>,
    store: &BrainStore,
    page_id: &str,
    now: i64,
) -> Result<BrainPage, BrainError> {
    require_read_scope(cfg)?;
    validate_opaque(page_id)?;
    let source = source_for(profile, Slot::GetPage)?;
    let adapter = match &source {
        Source::Tool(t) => Some(ArgAdapter::for_tool(t, AdapterRole::GetPage)?),
        Source::Resources => None,
        Source::Prompts => return Err(BrainError::Invalid("slot not mapped")),
    };
    let key = cache_key("page", &json!({"id": page_id}));
    let stale = || -> Result<BrainPage, BrainError> {
        let mut p: BrainPage = cache_read(store, &key, now)?;
        p.stale = true;
        Ok(p)
    };
    let Some(session) = session else { return stale() };
    let id_title = || scrub_text(page_id, MAX_TITLE_CHARS, false);

    let live = match (&source, &adapter) {
        (Source::Tool(t), Some(a)) => {
            let mut logical = Map::new();
            logical.insert("id".into(), Value::String(page_id.to_string()));
            let args = a.adapt(&logical)?;
            timed(session.call_tool(&t.name, Some(args))).await.and_then(|r| {
                if r.is_error.unwrap_or(false) {
                    return Err(BrainError::Invalid("tool_error"));
                }
                let degraded = normalize_rows(&r, ItemKind::Page).degraded;
                let p = normalize_page(&r);
                let title = if p.title.trim().is_empty() { id_title() } else { p.title };
                Ok((BrainPage { id: page_id.to_string(), title, body: p.body, uri: p.uri, truncated: p.truncated, stale: false }, degraded))
            })
        }
        _ => timed(session.read_resource(page_id)).await.map(|text| {
            let (body, truncated) = cap_bytes(&text, MAX_PAGE_BYTES);
            let title = profile
                .resources
                .iter()
                .find(|r| r.uri == page_id && !r.name.trim().is_empty())
                .map(|r| scrub_text(&r.name, MAX_TITLE_CHARS, false))
                .unwrap_or_else(id_title);
            (BrainPage { id: page_id.to_string(), title, body, uri: None, truncated, stale: false }, false)
        }),
    };
    match or_offline(live)? {
        None => stale(),
        Some((page, degraded)) => {
            if !degraded {
                cache_write(store, &key, "page", &page);
            }
            Ok(page)
        }
    }
}

pub async fn list_skills(
    cfg: &BrainConfig,
    profile: &CapabilityProfile,
    session: Option<&BrainSession>,
    store: &BrainStore,
    now: i64,
) -> Result<Vec<BrainSkill>, BrainError> {
    require_read_scope(cfg)?;
    let source = source_for(profile, Slot::Skills)?;
    let adapter = match &source {
        Source::Tool(t) => Some(ArgAdapter::for_tool(t, AdapterRole::ListPages)?),
        Source::Prompts => None,
        Source::Resources => return Err(BrainError::Invalid("slot not mapped")),
    };
    let key = cache_key("skills", &json!({}));
    let stale = || -> Result<Vec<BrainSkill>, BrainError> {
        let mut v: Vec<BrainSkill> = cache_read(store, &key, now)?;
        v.iter_mut().for_each(|s| s.stale = true);
        Ok(v)
    };
    let Some(session) = session else { return stale() };

    let live = match (&source, &adapter) {
        (Source::Tool(t), Some(a)) => {
            let mut logical = Map::new();
            logical.insert("limit".into(), json!(MAX_LIMIT));
            let args = a.adapt(&logical)?;
            timed(session.call_tool(&t.name, Some(args))).await.and_then(|r| {
                let n = normalize_rows(&r, ItemKind::Skill);
                if n.is_error {
                    return Err(BrainError::Invalid("tool_error"));
                }
                let skills = n
                    .rows
                    .into_iter()
                    .map(|r| BrainSkill {
                        id: r.id,
                        name: r.title,
                        description: Some(r.snippet).filter(|d| !d.is_empty()),
                        body: None,
                        stale: false,
                    })
                    .collect::<Vec<_>>();
                Ok((skills, n.degraded))
            })
        }
        _ => timed(session.list_prompts()).await.map(|ps| {
            let skills = ps
                .into_iter()
                .take(MAX_ROWS)
                .map(|p| BrainSkill { id: p.name.clone(), name: p.name, description: p.description, body: None, stale: false })
                .collect::<Vec<_>>();
            (skills, false)
        }),
    };
    match or_offline(live)? {
        None => stale(),
        Some((skills, degraded)) => {
            if !degraded {
                cache_write(store, &key, "skills", &skills);
            }
            Ok(skills)
        }
    }
}

pub async fn get_skill(
    cfg: &BrainConfig,
    profile: &CapabilityProfile,
    session: Option<&BrainSession>,
    store: &BrainStore,
    skill_id: &str,
    now: i64,
) -> Result<BrainSkill, BrainError> {
    require_read_scope(cfg)?;
    validate_opaque(skill_id)?;
    let source = source_for(profile, Slot::Skills)?;
    let adapter = match &source {
        Source::Tool(t) => Some(ArgAdapter::for_tool(t, AdapterRole::GetPage)?),
        Source::Prompts => None,
        Source::Resources => return Err(BrainError::Invalid("slot not mapped")),
    };
    let key = cache_key("skill", &json!({"id": skill_id}));
    let stale = || -> Result<BrainSkill, BrainError> {
        let mut s: BrainSkill = cache_read(store, &key, now)?;
        s.stale = true;
        Ok(s)
    };
    let Some(session) = session else { return stale() };
    let from_profile = || {
        profile.prompts.iter().find(|p| p.name == skill_id).and_then(|p| p.description.clone())
    };

    let live = match (&source, &adapter) {
        (Source::Tool(t), Some(a)) => {
            let mut logical = Map::new();
            logical.insert("id".into(), Value::String(skill_id.to_string()));
            let args = a.adapt(&logical)?;
            timed(session.call_tool(&t.name, Some(args))).await.and_then(|r| {
                if r.is_error.unwrap_or(false) {
                    return Err(BrainError::Invalid("tool_error"));
                }
                let degraded = normalize_rows(&r, ItemKind::Skill).degraded;
                let p = normalize_page(&r);
                let name = if p.title.trim().is_empty() { scrub_text(skill_id, MAX_TITLE_CHARS, false) } else { p.title };
                Ok((BrainSkill { id: skill_id.to_string(), name, description: None, body: Some(p.body), stale: false }, degraded))
            })
        }
        _ => timed(session.get_prompt(skill_id)).await.map(|text| {
            let (body, _) = cap_bytes(&text, MAX_PAGE_BYTES);
            let s = BrainSkill {
                id: skill_id.to_string(),
                name: scrub_text(skill_id, MAX_TITLE_CHARS, false),
                description: from_profile(),
                body: Some(body),
                stale: false,
            };
            (s, false)
        }),
    };
    match or_offline(live)? {
        None => stale(),
        Some((skill, degraded)) => {
            if !degraded {
                cache_write(store, &key, "skill", &skill);
            }
            Ok(skill)
        }
    }
}

// ---- allowlisted read-only tool calls (brain_read) ---------------------------------------------

/// The only tools `read_tool` will ever call. A plain const (audit R2): no runtime extension.
pub const READ_TOOLS: &[&str] = &[
    "get_brain_identity",
    "schema_stats",
    "get_brain_health",
    "list_pages",
    "get_ingest_log",
    "find_orphans",
    "sources_list",
    "get_tags",
    "whoami",
];
pub const MAX_READ_ARGS_BYTES: usize = 4096;
pub const MAX_READ_ARGS_DEPTH: usize = 4;

/// Nesting depth of a JSON value: a scalar is 0, `{}` / `[]` is 1, `{"a":{}}` is 2.
fn json_depth(v: &Value) -> usize {
    match v {
        Value::Object(m) => 1 + m.values().map(json_depth).max().unwrap_or(0),
        Value::Array(a) => 1 + a.iter().map(json_depth).max().unwrap_or(0),
        _ => 0,
    }
}

/// True when any key or string value anywhere in `v` holds a control character.
fn has_control(v: &Value) -> bool {
    match v {
        Value::String(s) => s.chars().any(char::is_control),
        Value::Object(m) => m.iter().any(|(k, v)| k.chars().any(char::is_control) || has_control(v)),
        Value::Array(a) => a.iter().any(has_control),
        _ => false,
    }
}

/// Static checks for a tool read, done before any connection: the tool is on the allowlist and
/// not write-shaped; the arguments are a JSON object (null means none) of at most 4096 bytes,
/// nested at most 4 deep, without control characters. Returns the arguments as an object.
pub fn validate_read_request(tool: &str, args: &Value) -> Result<Map<String, Value>, BrainError> {
    if !READ_TOOLS.contains(&tool) || crate::caps::writeish(tool) {
        return Err(BrainError::Invalid("tool not allowed"));
    }
    let obj = match args {
        Value::Null => Map::new(),
        Value::Object(m) => m.clone(),
        _ => return Err(BrainError::Invalid("arguments must be an object")),
    };
    let size = serde_json::to_vec(args).map_err(|_| BrainError::Invalid("invalid arguments"))?.len();
    if size > MAX_READ_ARGS_BYTES {
        return Err(BrainError::Invalid("arguments too large"));
    }
    if json_depth(args) > MAX_READ_ARGS_DEPTH {
        return Err(BrainError::Invalid("arguments too deep"));
    }
    if has_control(args) {
        return Err(BrainError::Invalid("invalid arguments"));
    }
    Ok(obj)
}

/// The text a tool returned: its text parts joined by newlines (structured content as JSON when
/// there is no text at all), scrubbed of hostile characters and capped at `MAX_PAGE_BYTES`.
pub fn read_result_text(result: &rmcp::model::CallToolResult) -> (String, bool) {
    let parts: Vec<&str> = result.content.iter().filter_map(|c| c.as_text()).map(|t| t.text.as_str()).collect();
    let joined = if parts.is_empty() {
        result.structured_content.as_ref().and_then(|v| serde_json::to_string_pretty(v).ok()).unwrap_or_default()
    } else {
        parts.join("\n")
    };
    cap_bytes(&scrub_text(&joined, usize::MAX, true), MAX_PAGE_BYTES)
}

/// Calls one allowlisted read-only tool on exactly this brain. Nothing is cached; the tool must be
/// one this brain actually offers. Arguments and result text are never logged.
pub async fn read_tool(
    cfg: &BrainConfig,
    profile: &CapabilityProfile,
    session: Option<&BrainSession>,
    tool: &str,
    args: &Value,
) -> Result<crate::types::BrainReadResult, BrainError> {
    require_read_scope(cfg)?;
    let args = validate_read_request(tool, args)?;
    if !profile.tools.iter().any(|t| t.name == tool) {
        return Err(BrainError::Invalid("tool not offered by this brain"));
    }
    let session = session.ok_or(BrainError::Offline)?;
    let result = timed(session.call_tool(tool, Some(args))).await?;
    let (out, truncated) = read_result_text(&result);
    let is_error = result.is_error.unwrap_or(false);
    let n = out.len();
    tracing::debug!(bytes = n, truncated, is_error, "tool read finished");
    Ok(crate::types::BrainReadResult { tool: tool.to_string(), text: out, is_error, truncated, stale: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_request_allowlist() {
        for t in READ_TOOLS {
            assert!(validate_read_request(t, &json!({})).is_ok(), "{t}");
            assert!(!crate::caps::writeish(t), "{t}");
        }
        for t in ["put_page", "remember", "delete_page", "search", "WHOAMI", "whoami ", "", "get_page"] {
            assert_eq!(validate_read_request(t, &json!({})), Err(BrainError::Invalid("tool not allowed")), "{t}");
        }
    }

    #[test]
    fn read_request_args_shape() {
        assert_eq!(validate_read_request("whoami", &Value::Null).unwrap(), Map::new());
        let m = validate_read_request("list_pages", &json!({"limit": 5, "tag": "x"})).unwrap();
        assert_eq!(m.len(), 2);
        for bad in [json!([]), json!("s"), json!(1), json!(true)] {
            assert!(validate_read_request("whoami", &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn read_request_args_size_depth_control() {
        // exactly at the size limit is fine, one byte over is not
        let pad = |n: usize| json!({"k": "x".repeat(n)});
        let base = serde_json::to_vec(&pad(0)).unwrap().len();
        assert!(validate_read_request("whoami", &pad(MAX_READ_ARGS_BYTES - base)).is_ok());
        assert_eq!(
            validate_read_request("whoami", &pad(MAX_READ_ARGS_BYTES - base + 1)),
            Err(BrainError::Invalid("arguments too large"))
        );
        // depth counts containers: the top-level object is 1
        assert!(validate_read_request("whoami", &json!({"a": {"b": {"c": {"d": 1}}}})).is_ok());
        assert!(validate_read_request("whoami", &json!({"a": {"b": [1, [2]]}})).is_ok());
        assert_eq!(
            validate_read_request("whoami", &json!({"a": {"b": {"c": {"d": {}}}}})),
            Err(BrainError::Invalid("arguments too deep"))
        );
        assert_eq!(validate_read_request("whoami", &json!({"a": [[[[1]]]]})), Err(BrainError::Invalid("arguments too deep")));
        for bad in [json!({"a": "x\u{0000}"}), json!({"a": ["ok", "b\nc"]}), json!({"k\u{7}": 1}), json!({"a": {"b": "\u{9b}"}})] {
            assert_eq!(validate_read_request("whoami", &bad), Err(BrainError::Invalid("invalid arguments")), "{bad}");
        }
    }

    fn result_of(content: Vec<&str>, structured: Option<Value>, is_error: Option<bool>) -> rmcp::model::CallToolResult {
        serde_json::from_value(json!({
            "content": content.iter().map(|t| json!({"type": "text", "text": t})).collect::<Vec<_>>(),
            "structuredContent": structured,
            "isError": is_error,
        }))
        .unwrap()
    }

    #[test]
    fn read_result_joins_scrubs_and_caps() {
        let r = result_of(
            vec!["line one\u{202E}", "two\tthree"],
            None,
            Some(false),
        );
        assert_eq!(read_result_text(&r), ("line one\ntwo\tthree".to_string(), false));

        let big = "é".repeat(MAX_PAGE_BYTES); // 2 bytes each: twice the cap
        let (text, truncated) = read_result_text(&result_of(vec![big.as_str()], None, None));
        assert!(truncated);
        assert!(text.len() <= MAX_PAGE_BYTES && text.len() >= MAX_PAGE_BYTES - 1);

        let s = result_of(vec![], Some(json!({"pages": 3})), None);
        let (text, truncated) = read_result_text(&s);
        assert!(!truncated);
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), json!({"pages": 3}));
    }

    #[test]
    fn query_validation() {
        assert!(validate_query("ok query").is_ok());
        assert!(validate_query("").is_err());
        assert!(validate_query("   ").is_err());
        assert!(validate_query("a\u{0007}b").is_err());
        assert!(validate_query("a\nb").is_err());
        assert!(validate_query(&"x".repeat(2000)).is_ok());
        assert!(validate_query(&"x".repeat(2001)).is_err());
    }

    #[test]
    fn non_search_slot_rejected() {
        assert!(slot_parts(Slot::Skills).is_err());
        assert!(slot_parts(Slot::GetPage).is_err());
        assert!(slot_parts(Slot::Search).is_ok());
    }
}
