//! Strictly read-only reader for local herd inboxes (`shared`, per-herd `<herd>/state/inbox`, and named).
//!
//! Reads from each discovered inbox root:
//! - `<root>/log.jsonl` (tail-capped at 8 MiB): all sent messages across roles and threads.
//! - `<root>/boxes/<addr>/{new,cur,done}/*.json`: mailbox state per recipient (plus fallback parse
//!   if a message exists in a box without a `log.jsonl` entry).
//! - `<root>/tick.log`: delivery nudge log (`herd-inbox tick`).
//!
//! Security & safety boundaries:
//! - Strictly read-only: NEVER creates, writes, moves, locks, or deletes any inbox file.
//! - Takes zero filesystem path arguments from the webview; always anchors under `$HOME`.
//! - Scrubs message subjects, bodies, and tick lines through Lattice's `redact::scrub`.

use super::local::{discover_in, named_inboxes_dir, same_dir, shared_inbox_root, valid_inbox_id};
use super::provision::list_existing_herd_names;
use crate::error::AppError;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TICK_BYTES: u64 = 1024 * 1024;
const MAX_MESSAGES: usize = 1000;
const MAX_TICKS: usize = 200;

/// Metadata about one discovered inbox root, returned to the webview for switching/badges.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InboxDescriptor {
    pub id: String,
    pub root: String,
    /// `shared` | `herd` | `named`
    pub scope: String,
    pub exists: bool,
    pub herds: Vec<String>,
    pub message_count: usize,
    pub unread_count: usize,
    pub open_questions_count: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InboxMessage {
    #[serde(default)]
    pub inbox_id: String,
    pub id: String,
    pub thread: String,
    pub in_reply_to: Option<String>,
    pub from: String,
    pub to: Vec<String>,
    pub kind: String,
    pub subject: String,
    pub body: String,
    pub priority: String,
    pub needs_reply: bool,
    pub created_sec: i64,
    pub recipient_states: BTreeMap<String, String>,
    pub unanswered: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InboxBoxSummary {
    #[serde(default)]
    pub inbox_id: String,
    pub address: String,
    pub role: String,
    pub herd: String,
    pub sent_count: usize,
    pub sent_by_kind: BTreeMap<String, usize>,
    pub unread_count: usize,
    pub open_count: usize,
    pub done_count: usize,
    pub open_questions_count: usize,
    pub oldest_unread_sec: Option<i64>,
    pub last_activity_sec: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InboxTickEvent {
    #[serde(default)]
    pub inbox_id: String,
    pub timestamp: String,
    pub address: String,
    pub detail: String,
    pub raw: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalHerdInboxSnapshot {
    pub active_inbox_id: String,
    pub inboxes: Vec<InboxDescriptor>,
    pub inbox_root: String,
    pub exists: bool,
    pub has_local_herds: bool,
    pub local_herds: Vec<String>,
    pub boxes: Vec<InboxBoxSummary>,
    pub messages: Vec<InboxMessage>,
    pub total_messages: usize,
    pub truncated: bool,
    pub ticks: Vec<InboxTickEvent>,
    pub read_at_ms: u64,
}

/// Internal discovered inbox record shared with `provision.rs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DiscoveredInbox {
    pub id: String,
    pub root: PathBuf,
    pub scope: String,
    pub herds: Vec<String>,
}

#[derive(Debug, Clone)]
struct ParsedMessage {
    id: String,
    thread: String,
    in_reply_to: Option<String>,
    from: String,
    to: Vec<String>,
    kind: String,
    subject: String,
    body: String,
    priority: String,
    needs_reply: bool,
    created_sec: i64,
    answered_by: Option<String>,
}

struct SingleInboxData {
    exists: bool,
    boxes: Vec<InboxBoxSummary>,
    messages: Vec<InboxMessage>,
    total_messages: usize,
    truncated: bool,
    ticks: Vec<InboxTickEvent>,
    unread_count: usize,
    open_questions_count: usize,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn parse_address(addr: &str) -> (String, String) {
    if let Some((role, herd)) = addr.split_once('@') {
        (role.to_string(), herd.to_string())
    } else {
        (addr.to_string(), String::new())
    }
}

/// Read up to the trailing `max_bytes` of a UTF-8 file; when truncated, drop the partial first line.
fn read_tail_text(path: &Path, max_bytes: u64) -> Result<(String, bool), AppError> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let truncated = len > max_bytes;
    if truncated {
        f.seek(SeekFrom::Start(len - max_bytes))?;
    }
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if truncated {
        if let Some(pos) = text.find('\n') {
            text = text[pos + 1..].to_string();
        } else {
            text.clear();
        }
    }
    Ok((text, truncated))
}

fn string_vec(v: Option<&serde_json::Value>) -> Vec<String> {
    let Some(val) = v else {
        return Vec::new();
    };
    if let Some(arr) = val.as_array() {
        arr.iter()
            .filter_map(|x| x.as_str().map(|s| s.trim().to_ascii_lowercase()))
            .filter(|s| !s.is_empty())
            .collect()
    } else if let Some(s) = val.as_str() {
        let t = s.trim().to_ascii_lowercase();
        if t.is_empty() {
            Vec::new()
        } else {
            vec![t]
        }
    } else {
        Vec::new()
    }
}

fn parse_message_value(v: &serde_json::Value, redact_fn: &impl Fn(&str) -> String) -> Option<ParsedMessage> {
    let id = v.get("id")?.as_str()?.trim().to_string();
    if id.is_empty() {
        return None;
    }
    let thread = v
        .get("thread")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&id)
        .to_string();
    let in_reply_to = v
        .get("in_reply_to")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let from = v
        .get("from")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string());

    let mut to = string_vec(v.get("to_all"));
    if to.is_empty() {
        to = string_vec(v.get("to"));
    }

    let kind = v
        .get("kind")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "update".to_string());
    let subject = redact_fn(v.get("subject").and_then(|x| x.as_str()).unwrap_or("").trim());
    let body = redact_fn(v.get("body").and_then(|x| x.as_str()).unwrap_or("").trim());
    let priority = v
        .get("priority")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "normal".to_string());
    let needs_reply = v
        .get("needs_reply")
        .and_then(|x| x.as_bool())
        .unwrap_or(kind == "question");
    let created_sec = v.get("created").and_then(|x| x.as_i64()).unwrap_or(0);
    let answered_by = v
        .get("answered_by")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    Some(ParsedMessage {
        id,
        thread,
        in_reply_to,
        from,
        to,
        kind,
        subject,
        body,
        priority,
        needs_reply,
        created_sec,
        answered_by,
    })
}

fn parse_ticks(inbox_id: &str, path: &Path, redact_fn: &impl Fn(&str) -> String) -> Vec<InboxTickEvent> {
    if !path.is_file() {
        return Vec::new();
    }
    let Ok((text, _)) = read_tail_text(path, MAX_TICK_BYTES) else {
        return Vec::new();
    };
    let mut events = Vec::new();
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let safe = redact_fn(trimmed);
        let parts: Vec<&str> = safe.splitn(3, char::is_whitespace).collect();
        let (timestamp, address, detail) = if parts.len() == 3
            && parts[0].len() == 10
            && parts[1].len() == 8
            && parts[0].as_bytes().get(4) == Some(&b'-')
            && parts[1].as_bytes().get(2) == Some(&b':')
        {
            let ts = format!("{} {}", parts[0], parts[1]);
            if let Some((addr, msg)) = parts[2].split_once(": ") {
                (ts, addr.trim().to_ascii_lowercase(), msg.trim().to_string())
            } else {
                (ts, String::new(), parts[2].trim().to_string())
            }
        } else {
            (String::new(), String::new(), safe.clone())
        };
        events.push(InboxTickEvent {
            inbox_id: inbox_id.to_string(),
            timestamp,
            address,
            detail,
            raw: safe,
        });
    }
    events.reverse();
    if events.len() > MAX_TICKS {
        events.truncate(MAX_TICKS);
    }
    events
}

#[derive(Default)]
struct BoxAcc {
    sent_count: usize,
    sent_by_kind: BTreeMap<String, usize>,
    unread_count: usize,
    open_count: usize,
    done_count: usize,
    open_questions_count: usize,
    oldest_unread_sec: Option<i64>,
    last_activity_sec: Option<i64>,
}

impl BoxAcc {
    fn bump_last(&mut self, ts: i64) {
        if ts <= 0 {
            return;
        }
        self.last_activity_sec = Some(match self.last_activity_sec {
            Some(prev) => prev.max(ts),
            None => ts,
        });
    }
}

/// Discover all inboxes under `home`: default `shared`, named inboxes under
/// `~/.local/share/herd/inboxes/*`, and every inbox resolved from local herds (`~/herd-*`).
pub(super) fn discover_inboxes_in(home: &Path) -> Vec<DiscoveredInbox> {
    let mut out: Vec<DiscoveredInbox> = vec![DiscoveredInbox {
        id: "shared".to_string(),
        root: shared_inbox_root(home),
        scope: "shared".to_string(),
        herds: Vec::new(),
    }];

    // Named inboxes under ~/.local/share/herd/inboxes/<id>.
    let named_dir = named_inboxes_dir(home);
    if let Ok(entries) = std::fs::read_dir(&named_dir) {
        let mut dirs: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if !p.is_dir() {
                    return None;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                valid_inbox_id(&name).then_some((name, p))
            })
            .collect();
        dirs.sort_by(|a, b| a.0.cmp(&b.0));
        for (id, root) in dirs {
            if !out.iter().any(|x| same_dir(&x.root, &root)) {
                let final_id = disambiguate_id(&out, &id);
                out.push(DiscoveredInbox {
                    id: final_id,
                    root,
                    scope: "named".to_string(),
                    herds: Vec::new(),
                });
            }
        }
    }

    // Merge every local herd's resolved inbox by directory path.
    for meta in discover_in(home) {
        if let Some(existing) = out.iter_mut().find(|x| same_dir(&x.root, &meta.inbox.root)) {
            if !existing.herds.contains(&meta.slug) {
                existing.herds.push(meta.slug);
            }
        } else {
            let final_id = disambiguate_id(&out, &meta.inbox.id);
            out.push(DiscoveredInbox {
                id: final_id,
                root: meta.inbox.root,
                scope: meta.inbox.scope,
                herds: vec![meta.slug],
            });
        }
    }

    for ib in &mut out {
        ib.herds.sort();
    }
    out.sort_by(|a, b| (a.id != "shared").cmp(&(b.id != "shared")).then_with(|| a.id.cmp(&b.id)));
    out
}

fn disambiguate_id(existing: &[DiscoveredInbox], desired: &str) -> String {
    if !existing.iter().any(|x| x.id == desired) {
        return desired.to_string();
    }
    for n in 2..=99 {
        let suffix = format!("-{n}");
        let max_prefix = 48 - suffix.len();
        let prefix = &desired[..desired.len().min(max_prefix)];
        let candidate = format!("{prefix}{suffix}");
        if !existing.iter().any(|x| x.id == candidate) {
            return candidate;
        }
    }
    desired.to_string()
}

/// Strictly read-only read of a single inbox root directory.
fn read_single_inbox(
    inbox_id: &str,
    inbox_root: &Path,
    redact_fn: &impl Fn(&str) -> String,
) -> Result<SingleInboxData, AppError> {
    if !inbox_root.is_dir() {
        return Ok(SingleInboxData {
            exists: false,
            boxes: Vec::new(),
            messages: Vec::new(),
            total_messages: 0,
            truncated: false,
            ticks: Vec::new(),
            unread_count: 0,
            open_questions_count: 0,
        });
    }

    // 1. Scan boxes/<addr>/{new,cur,done}/*.json without modifying files.
    let mut box_addrs: BTreeSet<String> = BTreeSet::new();
    let mut msg_states: HashMap<String, BTreeMap<String, String>> = HashMap::new();
    let mut box_files: Vec<(String, String, PathBuf)> = Vec::new();

    let boxes_dir = inbox_root.join("boxes");
    if let Ok(addr_entries) = std::fs::read_dir(&boxes_dir) {
        for entry in addr_entries.flatten() {
            let addr_path = entry.path();
            if !addr_path.is_dir() {
                continue;
            }
            let addr = entry.file_name().to_string_lossy().trim().to_ascii_lowercase();
            if addr.is_empty() {
                continue;
            }
            box_addrs.insert(addr.clone());
            for sub in ["new", "cur", "done"] {
                let sub_dir = addr_path.join(sub);
                let Ok(files) = std::fs::read_dir(&sub_dir) else {
                    continue;
                };
                for f in files.flatten() {
                    let p = f.path();
                    if !p.is_file() || p.extension().and_then(|e| e.to_str()) != Some("json") {
                        continue;
                    }
                    let Some(id) = p.file_stem().and_then(|s| s.to_str()).map(str::trim) else {
                        continue;
                    };
                    if id.is_empty() {
                        continue;
                    }
                    msg_states
                        .entry(id.to_string())
                        .or_default()
                        .insert(addr.clone(), sub.to_string());
                    box_files.push((addr.clone(), sub.to_string(), p));
                }
            }
        }
    }

    // 2. Read log.jsonl (tail-bounded to MAX_LOG_BYTES).
    let mut parsed_by_id: HashMap<String, ParsedMessage> = HashMap::new();
    let mut ordered_ids: Vec<String> = Vec::new();
    let mut log_truncated = false;

    let log_path = inbox_root.join("log.jsonl");
    if log_path.is_file() {
        let (text, tail_cut) = read_tail_text(&log_path, MAX_LOG_BYTES)?;
        log_truncated = tail_cut;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                continue;
            };
            let Some(m) = parse_message_value(&v, redact_fn) else {
                continue;
            };
            if !parsed_by_id.contains_key(&m.id) {
                ordered_ids.push(m.id.clone());
            }
            parsed_by_id.insert(m.id.clone(), m);
        }
    }

    // 3. Fallback: read any box JSON file whose message ID wasn't in log.jsonl.
    for (addr, _sub, path) in &box_files {
        let Some(stem_id) = path.file_stem().and_then(|s| s.to_str()).map(str::trim) else {
            continue;
        };
        if parsed_by_id.contains_key(stem_id) {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(path) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let Some(mut m) = parse_message_value(&v, redact_fn) else {
            continue;
        };
        if m.to.is_empty() {
            m.to.push(addr.clone());
        }
        ordered_ids.push(m.id.clone());
        parsed_by_id.insert(m.id.clone(), m);
    }

    // 4. Compute answered IDs from `in_reply_to` and `answered_by`.
    let mut answered_ids: HashSet<String> = HashSet::new();
    for m in parsed_by_id.values() {
        if let Some(parent) = &m.in_reply_to {
            answered_ids.insert(parent.clone());
        }
        if m.answered_by.is_some() {
            answered_ids.insert(m.id.clone());
        }
    }

    // 5. Build InboxMessages and aggregate BoxAcc statistics across all addresses.
    let mut boxes_map: HashMap<String, BoxAcc> = HashMap::new();
    for addr in &box_addrs {
        boxes_map.entry(addr.clone()).or_default();
    }

    let mut messages: Vec<InboxMessage> = Vec::with_capacity(ordered_ids.len());
    let mut open_questions_count = 0usize;
    for id in ordered_ids {
        let Some(m) = parsed_by_id.remove(&id) else {
            continue;
        };
        let states = msg_states.remove(&m.id).unwrap_or_default();
        let all_recipients_done = !states.is_empty() && states.values().all(|s| s == "done");
        let is_answered = answered_ids.contains(&m.id) || m.answered_by.is_some();
        let unanswered = m.needs_reply && !is_answered && !all_recipients_done;
        if unanswered {
            open_questions_count += 1;
        }

        // Sender stats
        {
            let sender = boxes_map.entry(m.from.clone()).or_default();
            sender.sent_count += 1;
            *sender.sent_by_kind.entry(m.kind.clone()).or_insert(0) += 1;
            sender.bump_last(m.created_sec);
        }

        // Recipient stats
        let mut seen_rcpt = HashSet::new();
        for addr in m.to.iter().chain(states.keys()) {
            if !seen_rcpt.insert(addr) {
                continue;
            }
            let acc = boxes_map.entry(addr.clone()).or_default();
            acc.bump_last(m.created_sec);
            match states.get(addr).map(String::as_str) {
                Some("new") => {
                    acc.unread_count += 1;
                    if m.created_sec > 0 {
                        acc.oldest_unread_sec = Some(match acc.oldest_unread_sec {
                            Some(prev) => prev.min(m.created_sec),
                            None => m.created_sec,
                        });
                    }
                    if m.needs_reply && !is_answered {
                        acc.open_questions_count += 1;
                    }
                }
                Some("cur") => {
                    acc.open_count += 1;
                    if m.needs_reply && !is_answered {
                        acc.open_questions_count += 1;
                    }
                }
                Some("done") => {
                    acc.done_count += 1;
                }
                _ => {}
            }
        }

        messages.push(InboxMessage {
            inbox_id: inbox_id.to_string(),
            id: m.id,
            thread: m.thread,
            in_reply_to: m.in_reply_to,
            from: m.from,
            to: m.to,
            kind: m.kind,
            subject: m.subject,
            body: m.body,
            priority: m.priority,
            needs_reply: m.needs_reply,
            created_sec: m.created_sec,
            recipient_states: states,
            unanswered,
        });
    }

    messages.sort_by(|a, b| b.created_sec.cmp(&a.created_sec).then_with(|| b.id.cmp(&a.id)));
    let total_messages = messages.len();
    let truncated = log_truncated || total_messages > MAX_MESSAGES;
    if messages.len() > MAX_MESSAGES {
        messages.truncate(MAX_MESSAGES);
    }

    let mut unread_count = 0usize;
    let mut boxes: Vec<InboxBoxSummary> = boxes_map
        .into_iter()
        .map(|(address, acc)| {
            unread_count += acc.unread_count;
            let (role, herd) = parse_address(&address);
            InboxBoxSummary {
                inbox_id: inbox_id.to_string(),
                address,
                role,
                herd,
                sent_count: acc.sent_count,
                sent_by_kind: acc.sent_by_kind,
                unread_count: acc.unread_count,
                open_count: acc.open_count,
                done_count: acc.done_count,
                open_questions_count: acc.open_questions_count,
                oldest_unread_sec: acc.oldest_unread_sec,
                last_activity_sec: acc.last_activity_sec,
            }
        })
        .collect();

    boxes.sort_by(|a, b| {
        (a.address != "operator")
            .cmp(&(b.address != "operator"))
            .then_with(|| a.herd.cmp(&b.herd))
            .then_with(|| a.role.cmp(&b.role))
            .then_with(|| a.address.cmp(&b.address))
    });

    let ticks = parse_ticks(inbox_id, &inbox_root.join("tick.log"), redact_fn);

    Ok(SingleInboxData {
        exists: true,
        boxes,
        messages,
        total_messages,
        truncated,
        ticks,
        unread_count,
        open_questions_count,
    })
}

/// Read local herd inbox snapshot(s) under `home` in strictly read-only mode.
///
/// When `requested_inbox` is:
/// - `Some("all")`: merges all discovered existing inboxes.
/// - `Some(id)`: returns ONLY the inbox matching `id` (errors if unknown/invalid).
/// - `None`: defaults to `"all"` when multiple inboxes exist on disk, else `"shared"`.
pub(super) fn read_inbox_in(
    home: &Path,
    requested_inbox: Option<&str>,
    redact_fn: impl Fn(&str) -> String,
) -> Result<LocalHerdInboxSnapshot, AppError> {
    let local_herds = list_existing_herd_names(home);
    let has_local_herds = !local_herds.is_empty();
    let discovered = discover_inboxes_in(home);

    let mut per_inbox: Vec<(DiscoveredInbox, SingleInboxData)> = Vec::with_capacity(discovered.len());
    for ib in discovered {
        let data = read_single_inbox(&ib.id, &ib.root, &redact_fn)?;
        per_inbox.push((ib, data));
    }

    let inboxes: Vec<InboxDescriptor> = per_inbox
        .iter()
        .map(|(ib, data)| InboxDescriptor {
            id: ib.id.clone(),
            root: ib.root.to_string_lossy().into_owned(),
            scope: ib.scope.clone(),
            exists: data.exists,
            herds: ib.herds.clone(),
            message_count: data.total_messages,
            unread_count: data.unread_count,
            open_questions_count: data.open_questions_count,
        })
        .collect();

    let existing_count = inboxes.iter().filter(|d| d.exists).count();
    let active_inbox_id = match requested_inbox.map(str::trim).filter(|s| !s.is_empty()) {
        Some("all") => "all".to_string(),
        Some(id) => {
            if !valid_inbox_id(id) || !per_inbox.iter().any(|(ib, _)| ib.id == id) {
                return Err(AppError::Invalid("unknown inbox id"));
            }
            id.to_string()
        }
        None => {
            if existing_count > 1 {
                "all".to_string()
            } else {
                "shared".to_string()
            }
        }
    };

    let (inbox_root, exists, scope_herds, mut boxes, mut messages, total_messages, truncated, mut ticks) =
        if active_inbox_id == "all" {
            let mut boxes = Vec::new();
            let mut messages = Vec::new();
            let mut ticks = Vec::new();
            let mut total_messages = 0usize;
            let mut truncated = false;
            let mut single_root: Option<String> = None;

            for (ib, data) in per_inbox {
                if !data.exists {
                    continue;
                }
                if single_root.is_none() {
                    single_root = Some(ib.root.to_string_lossy().into_owned());
                }
                total_messages += data.total_messages;
                truncated |= data.truncated;
                boxes.extend(data.boxes);
                messages.extend(data.messages);
                ticks.extend(data.ticks);
            }

            let root_label = match existing_count {
                0 => shared_inbox_root(home).to_string_lossy().into_owned(),
                1 => single_root.unwrap_or_else(|| shared_inbox_root(home).to_string_lossy().into_owned()),
                n => format!("{n} inboxes"),
            };
            (
                root_label,
                existing_count > 0,
                local_herds,
                boxes,
                messages,
                total_messages,
                truncated,
                ticks,
            )
        } else {
            let (ib, data) = per_inbox
                .into_iter()
                .find(|(ib, _)| ib.id == active_inbox_id)
                .ok_or(AppError::Invalid("unknown inbox id"))?;
            let herds = if ib.herds.is_empty() && ib.id == "shared" {
                local_herds
            } else {
                ib.herds
            };
            (
                ib.root.to_string_lossy().into_owned(),
                data.exists,
                herds,
                data.boxes,
                data.messages,
                data.total_messages,
                data.truncated,
                data.ticks,
            )
        };

    messages.sort_by(|a, b| b.created_sec.cmp(&a.created_sec).then_with(|| b.id.cmp(&a.id)));
    let truncated = truncated || messages.len() > MAX_MESSAGES;
    if messages.len() > MAX_MESSAGES {
        messages.truncate(MAX_MESSAGES);
    }

    ticks.sort_by(|a, b| b.timestamp.cmp(&a.timestamp).then_with(|| a.inbox_id.cmp(&b.inbox_id)));
    if ticks.len() > MAX_TICKS {
        ticks.truncate(MAX_TICKS);
    }

    boxes.sort_by(|a, b| {
        (a.inbox_id != "shared")
            .cmp(&(b.inbox_id != "shared"))
            .then_with(|| a.inbox_id.cmp(&b.inbox_id))
            .then_with(|| (a.address != "operator").cmp(&(b.address != "operator")))
            .then_with(|| a.herd.cmp(&b.herd))
            .then_with(|| a.role.cmp(&b.role))
            .then_with(|| a.address.cmp(&b.address))
    });

    Ok(LocalHerdInboxSnapshot {
        active_inbox_id,
        inboxes,
        inbox_root,
        exists,
        has_local_herds,
        local_herds: scope_herds,
        boxes,
        messages,
        total_messages,
        truncated,
        ticks,
        read_at_ms: now_ms(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn missing_inbox_returns_empty_snapshot_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let snap = read_inbox_in(tmp.path(), None, |s| s.to_string()).unwrap();
        assert_eq!(snap.active_inbox_id, "shared");
        assert!(!snap.exists);
        assert!(!snap.has_local_herds);
        assert!(snap.boxes.is_empty());
        assert!(snap.messages.is_empty());
        assert!(snap.ticks.is_empty());
        assert_eq!(snap.inboxes.len(), 1);
        assert_eq!(snap.inboxes[0].id, "shared");
        assert!(!snap.inboxes[0].exists);
    }

    #[test]
    fn reads_log_box_states_ticks_and_keeps_files_untouched() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        fs::create_dir_all(home.join("herd-main")).unwrap();

        let inbox = home.join(".local/share/herd/inbox");
        for sub in [
            "boxes/operator/new",
            "boxes/operator/cur",
            "boxes/operator/done",
            "boxes/orchestrator@main/new",
            "boxes/orchestrator@main/cur",
            "boxes/orchestrator@main/done",
            "boxes/lead-dev@main/new",
            "boxes/lead-dev@main/done",
        ] {
            fs::create_dir_all(inbox.join(sub)).unwrap();
        }

        // Message 1: lead-dev@main asks operator a question (still unread in operator/new -> unanswered).
        let q1 = r#"{"id":"20261210T080000-aa11","thread":"20261210T080000-aa11","in_reply_to":null,"from":"lead-dev@main","kind":"question","subject":"Approve deploy?","body":"Ready on Bearer secret-token-12345","priority":"high","needs_reply":true,"created":1000,"to":["operator"],"to_all":["operator"]}"#;
        fs::write(inbox.join("boxes/operator/new/20261210T080000-aa11.json"), q1).unwrap();

        // Message 2: orchestrator@main asks operator a question, then operator replies -> answered!
        let q2 = r#"{"id":"20261210T080100-bb22","thread":"20261210T080100-bb22","in_reply_to":null,"from":"orchestrator@main","kind":"question","subject":"Ship #34?","body":"All green","priority":"normal","needs_reply":true,"created":1100,"to":["operator"]}"#;
        let a2 = r#"{"id":"20261210T080200-cc33","thread":"20261210T080100-bb22","in_reply_to":"20261210T080100-bb22","from":"operator","kind":"answer","subject":"Re: Ship #34?","body":"Yes, ship it","priority":"normal","needs_reply":false,"created":1200,"to":["orchestrator@main"]}"#;
        fs::write(inbox.join("boxes/operator/done/20261210T080100-bb22.json"), q2).unwrap();
        fs::write(inbox.join("boxes/orchestrator@main/cur/20261210T080200-cc33.json"), a2).unwrap();

        // Message 3: fallback message only present in box, not in log.jsonl.
        let m3 = r#"{"id":"20261210T080300-dd44","thread":"20261210T080300-dd44","in_reply_to":null,"from":"pm-board-comms@main","kind":"update","subject":"Board synced","body":"Updated milestone","priority":"normal","needs_reply":false,"created":1300,"to":["orchestrator@main"]}"#;
        fs::write(inbox.join("boxes/orchestrator@main/new/20261210T080300-dd44.json"), m3).unwrap();

        fs::write(inbox.join("log.jsonl"), format!("{q1}\n{q2}\n{a2}\n")).unwrap();
        fs::write(
            inbox.join("tick.log"),
            "2026-12-10 08:01:10 orchestrator@main: agent working\n2026-12-10 08:03:20 orchestrator@main: nudged (1) sk-secret-value\n",
        )
        .unwrap();

        let snap = read_inbox_in(home, None, |s| {
            s.replace("secret-token-12345", "[REDACTED]")
                .replace("sk-secret-value", "[REDACTED]")
        })
        .unwrap();

        assert_eq!(snap.active_inbox_id, "shared");
        assert!(snap.exists);
        assert!(snap.has_local_herds);
        assert_eq!(snap.local_herds, vec!["main"]);
        assert_eq!(snap.total_messages, 4);
        assert!(!snap.truncated);

        // Messages sorted newest-first and tagged with inbox_id.
        assert_eq!(snap.messages[0].id, "20261210T080300-dd44");
        assert_eq!(snap.messages[0].inbox_id, "shared");
        assert_eq!(snap.messages[3].id, "20261210T080000-aa11");
        assert!(snap.messages[3].body.contains("[REDACTED]"));
        assert!(!snap.messages[3].body.contains("secret-token-12345"));
        assert!(snap.messages[3].unanswered);

        // q2 was answered via a2 (`in_reply_to`).
        let m_q2 = snap.messages.iter().find(|m| m.id == "20261210T080100-bb22").unwrap();
        assert!(!m_q2.unanswered);
        assert_eq!(m_q2.recipient_states.get("operator").map(String::as_str), Some("done"));

        // Box summaries: operator first, then sorted by (herd, role).
        assert_eq!(snap.boxes[0].address, "operator");
        assert_eq!(snap.boxes[0].sent_count, 1);
        assert_eq!(snap.boxes[0].unread_count, 1);
        assert_eq!(snap.boxes[0].done_count, 1);
        assert_eq!(snap.boxes[0].open_questions_count, 1);
        assert_eq!(snap.boxes[0].oldest_unread_sec, Some(1000));

        let orch = snap.boxes.iter().find(|b| b.address == "orchestrator@main").unwrap();
        assert_eq!(orch.sent_count, 1);
        assert_eq!(orch.sent_by_kind.get("question"), Some(&1));
        assert_eq!(orch.unread_count, 1);
        assert_eq!(orch.open_count, 1);

        let lead = snap.boxes.iter().find(|b| b.address == "lead-dev@main").unwrap();
        assert_eq!(lead.sent_count, 1);
        assert_eq!(lead.role, "lead-dev");
        assert_eq!(lead.herd, "main");

        // Ticks newest-first and scrubbed.
        assert_eq!(snap.ticks.len(), 2);
        assert_eq!(snap.ticks[0].address, "orchestrator@main");
        assert!(snap.ticks[0].detail.contains("[REDACTED]"));
        assert!(!snap.ticks[0].detail.contains("sk-secret-value"));

        // Read-only guarantee: unread message files stay untouched in `new/`.
        assert!(inbox.join("boxes/operator/new/20261210T080000-aa11.json").is_file());
        assert!(inbox.join("boxes/orchestrator@main/new/20261210T080300-dd44.json").is_file());
    }

    #[test]
    fn discovers_and_reads_shared_per_herd_and_named_inboxes() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();

        // 1. Shared inbox with herd `main`.
        fs::create_dir_all(home.join("herd-main")).unwrap();
        let shared = home.join(".local/share/herd/inbox");
        fs::create_dir_all(shared.join("boxes/operator/new")).unwrap();
        let s1 = r#"{"id":"s1","thread":"s1","in_reply_to":null,"from":"orchestrator@main","kind":"question","subject":"Shared Q","body":"From main","priority":"normal","needs_reply":true,"created":1000,"to":["operator"]}"#;
        fs::write(shared.join("boxes/operator/new/s1.json"), s1).unwrap();
        fs::write(shared.join("log.jsonl"), format!("{s1}\n")).unwrap();

        // 2. Separate per-herd inbox for `flutter` (mirrors ~/herd-flutter/state/inbox).
        let flutter = home.join("herd-flutter/state/inbox");
        fs::create_dir_all(flutter.join("boxes/operator/new")).unwrap();
        fs::create_dir_all(flutter.join("boxes/scroll-builder@flutter/cur")).unwrap();
        let f1 = r#"{"id":"f1","thread":"f1","in_reply_to":null,"from":"orchestrator@flutter","kind":"update","subject":"Flutter build","body":"Green","priority":"normal","needs_reply":false,"created":2000,"to":["operator","scroll-builder@flutter"]}"#;
        fs::write(flutter.join("boxes/operator/new/f1.json"), f1).unwrap();
        fs::write(flutter.join("boxes/scroll-builder@flutter/cur/f1.json"), f1).unwrap();
        fs::write(flutter.join("log.jsonl"), format!("{f1}\n")).unwrap();

        // 3. Named inbox under ~/.local/share/herd/inboxes/client-a.
        let named = home.join(".local/share/herd/inboxes/client-a");
        fs::create_dir_all(named.join("boxes/operator/done")).unwrap();
        let n1 = r#"{"id":"n1","thread":"n1","in_reply_to":null,"from":"lead@client","kind":"fyi","subject":"Client note","body":"FYI","priority":"normal","needs_reply":false,"created":1500,"to":["operator"]}"#;
        fs::write(named.join("boxes/operator/done/n1.json"), n1).unwrap();
        fs::write(named.join("log.jsonl"), format!("{n1}\n")).unwrap();

        // Default (`None`) with multiple existing inboxes selects "all".
        let all = read_inbox_in(home, None, |s| s.to_string()).unwrap();
        assert_eq!(all.active_inbox_id, "all");
        assert!(all.exists);
        assert_eq!(all.total_messages, 3);
        assert_eq!(all.inboxes.len(), 3);
        assert_eq!(all.inboxes.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["shared", "client-a", "flutter"]);
        assert_eq!(all.messages.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["f1", "n1", "s1"]);
        // Separate operator boxes retained per inbox.
        assert_eq!(all.boxes.iter().filter(|b| b.address == "operator").count(), 3);

        // Reading only `flutter` returns only flutter's mail and boxes.
        let only_flutter = read_inbox_in(home, Some("flutter"), |s| s.to_string()).unwrap();
        assert_eq!(only_flutter.active_inbox_id, "flutter");
        assert_eq!(only_flutter.messages.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["f1"]);
        assert_eq!(only_flutter.messages[0].inbox_id, "flutter");
        assert_eq!(only_flutter.local_herds, vec!["flutter"]);

        // Reading only `shared` excludes flutter and client-a.
        let only_shared = read_inbox_in(home, Some("shared"), |s| s.to_string()).unwrap();
        assert_eq!(only_shared.active_inbox_id, "shared");
        assert_eq!(only_shared.messages.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["s1"]);

        // Unknown / traversal IDs are rejected.
        assert!(read_inbox_in(home, Some("../etc"), |s| s.to_string()).is_err());
        assert!(read_inbox_in(home, Some("missing"), |s| s.to_string()).is_err());
    }
}
