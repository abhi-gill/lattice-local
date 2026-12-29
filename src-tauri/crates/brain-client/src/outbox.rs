//! Durable single-target remember outbox (plan 04-13 skeleton, 04-21 write path).
//!
//! A write is accepted only for ONE brain (`&WriteTarget`), queued first in that brain's own
//! store, then delivered by `send_one` to that brain's session only. The store IS the brain, so
//! no function here can read or write another brain's rows. An idempotency key is injected only
//! into a property the tool's input schema declares; a row whose delivery outcome is unknown and
//! that carries no such key becomes `uncertain` and is never auto-resent. Note text is never
//! logged or placed in an error, and write results are never cached (this module has no cache
//! access at all).
//!
//! `prepare_remember` takes a `&WriteTarget`; a collection of brains cannot be passed:
//!
//! ```compile_fail
//! use brain_client::{BrainId, BrainConfig};
//! use brain_client::outbox::prepare_remember;
//! fn fan_out(cfg: &BrainConfig, ids: Vec<BrainId>, p: &brain_client::types::CapabilityProfile) {
//!     let _ = prepare_remember(cfg, &ids, p, "x", None);
//! }
//! ```

use crate::caps::{AdapterRole, ArgAdapter, TEXT_ALIASES};
use crate::config::{BrainConfig, LocalScope};
use crate::error::BrainError;
use crate::id::{BrainId, WriteTarget};
use crate::session::{scrub_text, BrainSession};
use crate::store::BrainStore;
use crate::types::{CapabilityProfile, QueueItem, QueueState, Slot, SlotSource};
use rusqlite::{params, OptionalExtension};
use serde_json::{Map, Value};

pub const MAX_TEXT_CHARS: usize = 100_000;
const MAX_TITLE_CHARS: usize = 1_000;
const PREVIEW_CHARS: usize = 80;

/// A validated write, ready to be queued.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedWrite {
    pub tool: String,
    pub args_json: String,
    pub client_request_id: String,
    /// True when the tool declares an idempotency property and the key was injected.
    pub idempotent: bool,
}

fn now_s() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn internal<E>(_: E) -> BrainError {
    BrainError::Internal
}

fn clean_field(s: &str, max: usize, min: usize) -> Result<(), BrainError> {
    let n = s.chars().count();
    if n < min || n > max || s.contains('\0') {
        return Err(BrainError::Invalid("text length or content not allowed"));
    }
    Ok(())
}

/// Validates a remember request against the brain's local scopes and confirmed remember slot and
/// builds the tool arguments.
pub fn prepare_remember(
    cfg: &BrainConfig,
    target: &WriteTarget,
    profile: &CapabilityProfile,
    text: &str,
    title: Option<&str>,
) -> Result<PreparedWrite, BrainError> {
    if !cfg.scopes.contains(&LocalScope::Write) {
        return Err(BrainError::Scope);
    }
    if target.id() != &cfg.id || profile.brain_id != cfg.id {
        return Err(BrainError::Invalid("target does not match brain"));
    }
    let slot = profile.slots.iter().find(|s| s.slot == Slot::Remember);
    let tool_name = match slot {
        Some(s) if matches!(s.source, SlotSource::Override | SlotSource::Preset) && s.confirmed => s.tool.as_deref(),
        _ => None,
    }
    .ok_or(BrainError::Invalid("remember is not mapped"))?;
    let tool = profile
        .tools
        .iter()
        .find(|t| t.name == tool_name)
        .ok_or(BrainError::Invalid("remember tool not found"))?;
    clean_field(text, MAX_TEXT_CHARS, 1)?;
    if let Some(t) = title {
        clean_field(t, MAX_TITLE_CHARS, 0)?;
    }
    let adapter = ArgAdapter::for_tool(tool, AdapterRole::Remember)?;
    let mut logical = Map::new();
    logical.insert("text".into(), Value::String(text.to_string()));
    if let Some(t) = title.filter(|t| !t.is_empty()) {
        logical.insert("title".into(), Value::String(t.to_string()));
    }
    let client_request_id = uuid::Uuid::new_v4().to_string();
    let idempotent = adapter.property_for("idempotency").is_some();
    if idempotent {
        logical.insert("idempotency".into(), Value::String(client_request_id.clone()));
    }
    let args = adapter.adapt(&logical)?;
    Ok(PreparedWrite {
        tool: tool.name.clone(),
        args_json: serde_json::to_string(&Value::Object(args)).map_err(internal)?,
        client_request_id,
        idempotent,
    })
}

/// Queues a prepared write (state `pending`) in this brain's store.
pub fn enqueue(store: &BrainStore, prepared: &PreparedWrite, endpoint_fp: &str) -> Result<i64, BrainError> {
    store
        .with_conn(|c| {
            c.execute(
                "INSERT INTO outbox(client_request_id, tool, args_json, endpoint_fp, state, attempts, created_at, idempotent)
                 VALUES(?1, ?2, ?3, ?4, 'pending', 0, ?5, ?6)",
                params![
                    prepared.client_request_id,
                    prepared.tool,
                    prepared.args_json,
                    endpoint_fp,
                    now_s(),
                    i64::from(prepared.idempotent)
                ],
            )?;
            Ok(c.last_insert_rowid())
        })
        .map_err(internal)
}

fn state_of(s: &str) -> QueueState {
    match s {
        "pending" => QueueState::Pending,
        "sending" => QueueState::Sending,
        "sent" => QueueState::Sent,
        "failed" => QueueState::Failed,
        "uncertain" => QueueState::Uncertain,
        "held" => QueueState::Held,
        _ => QueueState::BlockedAuth,
    }
}

fn state_str(s: QueueState) -> &'static str {
    match s {
        QueueState::Pending => "pending",
        QueueState::Sending => "sending",
        QueueState::Sent => "sent",
        QueueState::Failed => "failed",
        QueueState::Uncertain => "uncertain",
        QueueState::Held => "held",
        QueueState::BlockedAuth => "blocked_auth",
    }
}

fn preview_of(args_json: &str) -> String {
    let v: Value = serde_json::from_str(args_json).unwrap_or(Value::Null);
    let text = TEXT_ALIASES.iter().find_map(|k| v.get(*k).and_then(Value::as_str)).unwrap_or("");
    scrub_text(text, PREVIEW_CHARS, false)
}

type Row = (i64, String, String, String, String, i64, Option<String>, i64);

const SELECT: &str =
    "SELECT id, client_request_id, tool, args_json, state, attempts, last_error, created_at FROM outbox";

fn brain_id_of(store: &BrainStore) -> Result<BrainId, BrainError> {
    let s: String = store.with_conn(|c| c.query_row("SELECT brain_id FROM meta LIMIT 1", [], |r| r.get(0))).map_err(internal)?;
    BrainId::parse(&s)
}

fn item(brain_id: &BrainId, r: Row) -> QueueItem {
    QueueItem {
        id: r.0,
        brain_id: brain_id.clone(),
        client_request_id: r.1,
        tool: r.2,
        state: state_of(&r.4),
        attempts: r.5.max(0) as u32,
        last_error: r.6,
        created_at: r.7,
        preview: preview_of(&r.3),
    }
}

fn map_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?))
}

/// All queued writes of this brain, newest first.
pub fn list(store: &BrainStore) -> Result<Vec<QueueItem>, BrainError> {
    let id = brain_id_of(store)?;
    let rows = store
        .with_conn(|c| {
            let mut st = c.prepare(&format!("{SELECT} ORDER BY id DESC"))?;
            let v = st.query_map([], map_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(v)
        })
        .map_err(internal)?;
    Ok(rows.into_iter().map(|r| item(&id, r)).collect())
}

pub fn get(store: &BrainStore, id: i64) -> Result<Option<QueueItem>, BrainError> {
    let bid = brain_id_of(store)?;
    let row = store
        .with_conn(|c| c.query_row(&format!("{SELECT} WHERE id=?1"), params![id], map_row).optional())
        .map_err(internal)?;
    Ok(row.map(|r| item(&bid, r)))
}

/// Moves a row along one legal edge; an illegal edge (or a missing row) is an error.
fn transition(
    store: &BrainStore,
    id: i64,
    from: &[QueueState],
    to: QueueState,
    err: Option<&'static str>,
    bump_attempts: bool,
    next_at: Option<i64>,
) -> Result<(), BrainError> {
    let list = from.iter().map(|s| format!("'{}'", state_str(*s))).collect::<Vec<_>>().join(",");
    let sent_at = (to == QueueState::Sent).then(now_s);
    let n = store
        .with_conn(|c| {
            c.execute(
                &format!(
                    "UPDATE outbox SET state=?1, last_error=?2, attempts=attempts+?3, next_attempt_at=?4,
                     sent_at=COALESCE(?5, sent_at) WHERE id=?6 AND state IN ({list})"
                ),
                params![state_str(to), err, i64::from(bump_attempts), next_at, sent_at, id],
            )
        })
        .map_err(internal)?;
    if n == 1 {
        Ok(())
    } else {
        Err(BrainError::Invalid("illegal queue transition"))
    }
}

use QueueState::*;

pub fn mark_sending(store: &BrainStore, id: i64) -> Result<(), BrainError> {
    transition(store, id, &[Pending], Sending, None, true, None)
}
pub fn mark_sent(store: &BrainStore, id: i64) -> Result<(), BrainError> {
    transition(store, id, &[Sending], Sent, None, false, None)
}
pub fn mark_failed(store: &BrainStore, id: i64, reason: &'static str) -> Result<(), BrainError> {
    transition(store, id, &[Sending, Pending], Failed, Some(reason), false, None)
}
pub fn mark_pending_retry(store: &BrainStore, id: i64, next_at: i64, reason: &'static str) -> Result<(), BrainError> {
    transition(store, id, &[Sending], Pending, Some(reason), false, Some(next_at))
}
/// Pauses one in-flight row for authentication. The attempt that hit the 401 is given back, so a
/// credential problem never burns the retry budget.
pub fn mark_blocked_auth(store: &BrainStore, id: i64) -> Result<(), BrainError> {
    let n = store
        .with_conn(|c| {
            c.execute(
                "UPDATE outbox SET state='blocked_auth', last_error='auth_required', next_attempt_at=NULL,
                 attempts=MAX(attempts-1, 0) WHERE id=?1 AND state='sending'",
                params![id],
            )
        })
        .map_err(internal)?;
    if n == 1 {
        Ok(())
    } else {
        Err(BrainError::Invalid("illegal queue transition"))
    }
}
pub fn mark_uncertain(store: &BrainStore, id: i64, reason: &'static str) -> Result<(), BrainError> {
    transition(store, id, &[Sending], Uncertain, Some(reason), false, None)
}
pub fn mark_held(store: &BrainStore, id: i64, reason: &'static str) -> Result<(), BrainError> {
    transition(store, id, &[Pending, Failed, BlockedAuth], Held, Some(reason), false, None)
}

/// User action: a held item is released to the brain's CURRENT endpoint (`new_fp`). The caller
/// must have obtained an explicit confirmation first.
pub fn release_held(store: &BrainStore, id: i64, new_fp: &str) -> Result<(), BrainError> {
    let n = store
        .with_conn(|c| {
            c.execute(
                "UPDATE outbox SET state='pending', endpoint_fp=?1, last_error=NULL, next_attempt_at=NULL
                 WHERE id=?2 AND state='held'",
                params![new_fp, id],
            )
        })
        .map_err(internal)?;
    if n == 1 {
        Ok(())
    } else {
        Err(BrainError::Invalid("illegal queue transition"))
    }
}

/// User action: a failed or uncertain item goes back to `pending` with a fresh attempt budget.
/// For an uncertain item without a key this is the user's own decision to risk a duplicate.
pub fn retry(store: &BrainStore, id: i64) -> Result<(), BrainError> {
    let n = store
        .with_conn(|c| {
            c.execute(
                "UPDATE outbox SET state='pending', attempts=0, last_error=NULL, next_attempt_at=NULL
                 WHERE id=?1 AND state IN ('failed','uncertain')",
                params![id],
            )
        })
        .map_err(internal)?;
    if n == 1 {
        Ok(())
    } else {
        Err(BrainError::Invalid("illegal queue transition"))
    }
}

/// User action: removes an item in any state except `sending`.
pub fn discard(store: &BrainStore, id: i64) -> Result<(), BrainError> {
    let n = store
        .with_conn(|c| c.execute("DELETE FROM outbox WHERE id=?1 AND state<>'sending'", params![id]))
        .map_err(internal)?;
    if n == 1 {
        Ok(())
    } else {
        Err(BrainError::Invalid("queue item cannot be discarded"))
    }
}

/// Startup recovery: whatever was `sending` when the process died has an unknown outcome.
pub fn recover_after_crash(store: &BrainStore) -> Result<usize, BrainError> {
    store
        .with_conn(|c| {
            c.execute("UPDATE outbox SET state='uncertain', last_error='crash' WHERE state='sending'", [])
        })
        .map_err(internal)
}

/// The credential works again: every `blocked_auth` row is pending again.
pub fn resume_blocked_auth(store: &BrainStore) -> Result<usize, BrainError> {
    store
        .with_conn(|c| {
            c.execute(
                "UPDATE outbox SET state='pending', last_error=NULL, next_attempt_at=NULL WHERE state='blocked_auth'",
                [],
            )
        })
        .map_err(internal)
}

/// The brain needs (re-)authentication: every waiting row pauses until the credential is back.
pub fn pause_for_auth(store: &BrainStore) -> Result<usize, BrainError> {
    store
        .with_conn(|c| {
            c.execute(
                "UPDATE outbox SET state='blocked_auth', last_error='auth_required', next_attempt_at=NULL WHERE state='pending'",
                [],
            )
        })
        .map_err(internal)
}

/// Retry schedule. Injectable so tests run in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplayConfig {
    pub base_backoff_ms: u64,
    pub max_backoff_ms: u64,
    pub max_attempts: u32,
    pub jitter_pct: u32,
}

impl Default for ReplayConfig {
    fn default() -> Self {
        Self { base_backoff_ms: 5_000, max_backoff_ms: 900_000, max_attempts: 8, jitter_pct: 20 }
    }
}

/// `min(max, base * 2^prior_attempts)` plus or minus `jitter_pct` percent; `r` is uniform in [0,1).
pub fn backoff_ms(rc: &ReplayConfig, prior_attempts: u32, r: f64) -> i64 {
    let raw = rc.base_backoff_ms.saturating_mul(1u64 << prior_attempts.min(30)).min(rc.max_backoff_ms) as f64;
    let jitter = raw * f64::from(rc.jitter_pct) / 100.0 * (2.0 * r.clamp(0.0, 1.0) - 1.0);
    (raw + jitter).max(0.0) as i64
}

/// A cheap, non-cryptographic source of uniform [0,1) values for backoff jitter.
pub fn default_rng() -> impl FnMut() -> f64 {
    let mut x = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1))
        | 1;
    move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 11) as f64 / (1u64 << 53) as f64
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// What one replay pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplayReport {
    pub sent: u32,
    pub failed: u32,
    pub held: u32,
    /// The brain could not be reached; the pass stopped (a down server is not hammered).
    pub offline: bool,
    /// The credential was rejected; the whole queue is paused as `blocked_auth`.
    pub blocked_auth: bool,
    /// Earliest time (ms) a waiting row becomes due again.
    pub next_at_ms: Option<i64>,
}

/// When the next replay pass has something to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    /// Nothing to deliver automatically.
    Idle,
    /// A row is due now.
    Now,
    /// The earliest row becomes due at this time (ms).
    At(i64),
}

/// Looks at the queue without sending anything.
pub fn next_wake(store: &BrainStore, now_ms: i64) -> Result<Wake, BrainError> {
    let (due, earliest): (i64, Option<i64>) = store
        .with_conn(|c| {
            c.query_row(
                "SELECT COALESCE(SUM(CASE WHEN (state='pending' AND COALESCE(next_attempt_at,0) <= ?1)
                                           OR (state='uncertain' AND idempotent=1) THEN 1 ELSE 0 END),0),
                        MIN(CASE WHEN state='pending' THEN next_attempt_at END)
                 FROM outbox",
                params![now_ms],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
        })
        .map_err(internal)?;
    Ok(if due > 0 {
        Wake::Now
    } else {
        match earliest {
            Some(t) => Wake::At(t),
            None => Wake::Idle,
        }
    })
}

struct Outcome {
    state: QueueState,
    next_at: Option<i64>,
}

/// One delivery attempt of one row to THIS brain's session.
#[allow(clippy::too_many_arguments)]
async fn attempt(
    store: &BrainStore,
    session: &BrainSession,
    cfg: &BrainConfig,
    id: i64,
    current_fp: &str,
    rc: &ReplayConfig,
    now_ms: i64,
    rng: &mut (dyn FnMut() -> f64 + Send),
) -> Result<Outcome, BrainError> {
    if brain_id_of(store)? != cfg.id {
        return Err(BrainError::Internal);
    }
    let row: Option<(String, String, String, i64, i64)> = store
        .with_conn(|c| {
            c.query_row(
                "SELECT endpoint_fp, tool, args_json, idempotent, attempts FROM outbox WHERE id=?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
        })
        .map_err(internal)?;
    let (fp, tool, args_json, idempotent, prior) = row.ok_or(BrainError::Invalid("unknown queue item"))?;
    let done = |state| Ok(Outcome { state, next_at: None });
    if fp != current_fp {
        mark_held(store, id, "endpoint_changed")?;
        return done(Held);
    }
    if !cfg.scopes.contains(&LocalScope::Write) {
        mark_failed(store, id, "scope")?;
        return done(Failed);
    }
    if prior >= i64::from(rc.max_attempts) {
        mark_failed(store, id, "max_attempts")?;
        return done(Failed);
    }
    let args = match serde_json::from_str::<Value>(&args_json) {
        Ok(Value::Object(m)) => m,
        _ => {
            mark_failed(store, id, "bad_row")?;
            return done(Failed);
        }
    };
    mark_sending(store, id)?;
    match session.call_tool(&tool, Some(args)).await {
        Ok(r) if r.is_error.unwrap_or(false) => {
            mark_failed(store, id, "tool_error")?;
            done(Failed)
        }
        Ok(_) => {
            mark_sent(store, id)?;
            done(Sent)
        }
        Err(BrainError::AuthRequired) => {
            mark_blocked_auth(store, id)?;
            done(BlockedAuth)
        }
        Err(BrainError::Offline) if idempotent == 1 => {
            let next = now_ms + backoff_ms(rc, prior.max(0) as u32, rng());
            mark_pending_retry(store, id, next, "offline")?;
            Ok(Outcome { state: Pending, next_at: Some(next) })
        }
        // Delivery outcome unknown and no key to deduplicate with: never auto-resend.
        Err(BrainError::Offline) => {
            mark_uncertain(store, id, "outcome_unknown")?;
            done(Uncertain)
        }
        Err(_) => {
            mark_failed(store, id, "send_failed")?;
            done(Failed)
        }
    }
}

/// Delivers one queued write to THIS brain's session (default schedule). Returns the resulting state.
pub async fn send_one(
    store: &BrainStore,
    session: &BrainSession,
    cfg: &BrainConfig,
    id: i64,
    current_fp: &str,
) -> Result<QueueState, BrainError> {
    let mut rng = default_rng();
    Ok(attempt(store, session, cfg, id, current_fp, &ReplayConfig::default(), now_ms(), &mut rng).await?.state)
}

/// One replay pass over THIS brain's queue, in id order. Only this brain's store and session are
/// involved. Pending rows are sent when due; an `uncertain` row is sent again only when it carries
/// a tool-declared idempotency key (same client request id), otherwise it waits for the user.
/// `held` and `blocked_auth` rows are skipped. The pass stops at the first sign that the brain is
/// unreachable or rejects the credential.
pub async fn run_once(
    store: &BrainStore,
    session: &BrainSession,
    cfg: &BrainConfig,
    rc: &ReplayConfig,
    current_fp: &str,
    now_ms: i64,
    rng: &mut (dyn FnMut() -> f64 + Send),
) -> Result<ReplayReport, BrainError> {
    if brain_id_of(store)? != cfg.id {
        return Err(BrainError::Internal);
    }
    let rows: Vec<(i64, String, i64, Option<i64>)> = store
        .with_conn(|c| {
            let mut st = c.prepare(
                "SELECT id, state, idempotent, next_attempt_at FROM outbox WHERE state IN ('pending','uncertain') ORDER BY id",
            )?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            v.collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(internal)?;
    let mut rep = ReplayReport::default();
    for (id, state, idempotent, next_at) in rows {
        if state == "uncertain" {
            if idempotent != 1 {
                continue;
            }
            transition(store, id, &[Uncertain], Pending, None, false, None)?;
        } else if let Some(t) = next_at.filter(|t| *t > now_ms) {
            // Order is preserved: later rows wait behind one that is backing off.
            rep.next_at_ms = Some(t);
            break;
        }
        let out = attempt(store, session, cfg, id, current_fp, rc, now_ms, rng).await?;
        match out.state {
            Sent => rep.sent += 1,
            Failed => rep.failed += 1,
            Held => rep.held += 1,
            Pending => {
                rep.offline = true;
                rep.next_at_ms = out.next_at;
                break;
            }
            Uncertain => {
                rep.offline = true;
                break;
            }
            BlockedAuth => {
                pause_for_auth(store)?;
                rep.blocked_auth = true;
                break;
            }
            Sending => break,
        }
    }
    Ok(rep)
}
