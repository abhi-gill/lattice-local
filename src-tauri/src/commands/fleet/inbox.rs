//! Strictly read-only reader for the local herd inbox (`~/.local/share/herd/inbox`).
//!
//! Reads:
//! - `~/.local/share/herd/inbox/log.jsonl` (tail-capped at 8 MiB): all sent messages across roles
//!   and threads.
//! - `~/.local/share/herd/inbox/boxes/<addr>/{new,cur,done}/*.json`: mailbox state per recipient
//!   (plus fallback parse if a message exists in a box without a `log.jsonl` entry).
//! - `~/.local/share/herd/inbox/tick.log`: delivery nudge log (`herd-inbox tick`).
//!
//! Security & safety boundaries:
//! - Strictly read-only: NEVER creates, writes, moves, locks, or deletes any inbox file.
//! - Takes zero filesystem path arguments from the webview; always anchors under `$HOME`.
//! - Scrubs message subjects, bodies, and tick lines through Lattice's `redact::scrub`.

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

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InboxMessage {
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
    pub timestamp: String,
    pub address: String,
    pub detail: String,
    pub raw: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalHerdInboxSnapshot {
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

fn parse_ticks(path: &Path, redact_fn: &impl Fn(&str) -> String) -> Vec<InboxTickEvent> {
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

/// Read the local herd inbox snapshot under `home/.local/share/herd/inbox` in strictly read-only mode.
pub(super) fn read_inbox_in(
    home: &Path,
    redact_fn: impl Fn(&str) -> String,
) -> Result<LocalHerdInboxSnapshot, AppError> {
    let local_herds = list_existing_herd_names(home);
    let has_local_herds = !local_herds.is_empty();
    let inbox_root = home.join(".local").join("share").join("herd").join("inbox");
    let root_str = inbox_root.to_string_lossy().into_owned();

    if !inbox_root.is_dir() {
        return Ok(LocalHerdInboxSnapshot {
            inbox_root: root_str,
            exists: false,
            has_local_herds,
            local_herds,
            boxes: Vec::new(),
            messages: Vec::new(),
            total_messages: 0,
            truncated: false,
            ticks: Vec::new(),
            read_at_ms: now_ms(),
        });
    }

    // 1. Scan boxes/<addr>/{new,cur,done}/*.json without reading or modifying files yet.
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
            let Some(m) = parse_message_value(&v, &redact_fn) else {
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
        let Some(mut m) = parse_message_value(&v, &redact_fn) else {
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
    for id in ordered_ids {
        let Some(m) = parsed_by_id.remove(&id) else {
            continue;
        };
        let states = msg_states.remove(&m.id).unwrap_or_default();
        let all_recipients_done = !states.is_empty() && states.values().all(|s| s == "done");
        let is_answered = answered_ids.contains(&m.id) || m.answered_by.is_some();
        let unanswered = m.needs_reply && !is_answered && !all_recipients_done;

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

    let mut boxes: Vec<InboxBoxSummary> = boxes_map
        .into_iter()
        .map(|(address, acc)| {
            let (role, herd) = parse_address(&address);
            InboxBoxSummary {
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

    let ticks = parse_ticks(&inbox_root.join("tick.log"), &redact_fn);

    Ok(LocalHerdInboxSnapshot {
        inbox_root: root_str,
        exists: true,
        has_local_herds,
        local_herds,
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
        let snap = read_inbox_in(tmp.path(), |s| s.to_string()).unwrap();
        assert!(!snap.exists);
        assert!(!snap.has_local_herds);
        assert!(snap.boxes.is_empty());
        assert!(snap.messages.is_empty());
        assert!(snap.ticks.is_empty());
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

        let snap = read_inbox_in(home, |s| s.replace("secret-token-12345", "[REDACTED]").replace("sk-secret-value", "[REDACTED]")).unwrap();

        assert!(snap.exists);
        assert!(snap.has_local_herds);
        assert_eq!(snap.local_herds, vec!["main"]);
        assert_eq!(snap.total_messages, 4);
        assert!(!snap.truncated);

        // Messages sorted newest-first.
        assert_eq!(snap.messages[0].id, "20261210T080300-dd44");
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
}
