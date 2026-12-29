//! Read-only fan-out across a ReadScope (plan 04-17).
//!
//! One isolated task per brain on a `JoinSet`, each with its own timeout. A brain that fails, is
//! offline, times out or panics yields a `brainDone ok=false` for that brain only; exactly one
//! `done` ends the stream. Rows keep the attribution `read_one` gave them; ranks stay per brain
//! (the cross-brain merge happens in the UI). This module has no write entry points.
//!
//! Events are emitted by the coordinating loop only, so per-brain order is always
//! `start < batch* < brainDone` and `done` is last, whatever the tasks do.

use crate::config::BrainConfig;
use crate::error::BrainError;
use crate::id::BrainId;
use crate::reads::{read_one, ReadOutcome};
use crate::session::BrainSession;
use crate::store::BrainStore;
use crate::types::{BrainSearchEvent, CapabilityProfile, Slot};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{watch, Semaphore};
use tokio::task::JoinSet;

/// Rows per `batch` event.
pub const BATCH_ROWS: usize = 25;
/// Brains read at the same time.
pub const MAX_CONCURRENCY: usize = 8;
/// Default per-brain budget.
pub const DEFAULT_BRAIN_TIMEOUT: Duration = Duration::from_secs(30);

pub type EventSink = Arc<dyn Fn(BrainSearchEvent) + Send + Sync>;
pub type ReadFuture = Pin<Box<dyn Future<Output = Result<ReadOutcome, BrainError>> + Send>>;

/// Everything one brain's read needs, all of it that brain's own. There is deliberately no
/// shared client or store anywhere in the fan-out.
pub struct BrainReadCtx {
    pub cfg: BrainConfig,
    pub profile: CapabilityProfile,
    pub session: Option<Arc<BrainSession>>,
    pub store: Arc<BrainStore>,
}

/// Cancels a running fan-out. Cheap to clone; every clone controls the same search.
#[derive(Clone)]
pub struct CancelToken {
    tx: Arc<watch::Sender<bool>>,
    rx: watch::Receiver<bool>,
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    pub fn new() -> Self {
        let (tx, rx) = watch::channel(false);
        Self { tx: Arc::new(tx), rx }
    }

    pub fn cancel(&self) {
        self.tx.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    /// Resolves once cancelled (immediately if it already was).
    pub async fn cancelled(&self) {
        let mut rx = self.rx.clone();
        let _ = rx.wait_for(|c| *c).await;
    }
}

/// Static reason for a brain that could not be read. Skips (no mapped slot, disabled) get their
/// own words; everything else is the error code. Never carries caller text.
fn err_text(e: &BrainError) -> String {
    match e {
        BrainError::Invalid("slot not mapped" | "slot tool missing") => "[brain/slot]".to_string(),
        BrainError::Invalid("brain disabled") => "[brain/disabled]".to_string(),
        _ => format!("[brain/{}]", e.code()),
    }
}

/// Generic engine: `job` produces the read for one brain id. Used directly by the command layer
/// (which connects lazily inside the job) and by `fan_out` (which already holds contexts).
pub async fn fan_out_with<F>(
    search_id: u64,
    ids: Vec<BrainId>,
    cancel: CancelToken,
    per_brain_timeout: Duration,
    sink: EventSink,
    job: F,
) where
    F: Fn(BrainId) -> ReadFuture,
{
    let sid = search_id.to_string();
    let sem = Arc::new(Semaphore::new(MAX_CONCURRENCY));
    let mut set: JoinSet<(BrainId, Option<Result<ReadOutcome, BrainError>>)> = JoinSet::new();
    let mut task_brain: HashMap<tokio::task::Id, BrainId> = HashMap::new();
    let mut pending: HashSet<BrainId> = HashSet::new();

    for id in ids {
        if !pending.insert(id.clone()) {
            continue; // duplicates collapse
        }
        sink(BrainSearchEvent::Start { id: sid.clone(), brain_id: id.clone() });
        let fut = job(id.clone());
        let sem = sem.clone();
        let tid = id.clone();
        let handle = set.spawn(async move {
            let _permit = sem.acquire_owned().await;
            // `None` means the per-brain budget ran out.
            let res = tokio::time::timeout(per_brain_timeout, fut).await.ok();
            (tid, res)
        });
        task_brain.insert(handle.id(), id);
    }

    let mut cancelled = false;
    while !set.is_empty() {
        tokio::select! {
            biased;
            _ = cancel.cancelled(), if !cancelled => {
                cancelled = true;
                set.abort_all();
            }
            joined = set.join_next_with_id() => {
                let Some(joined) = joined else { break };
                match joined {
                    Ok((tid, (id, res))) => {
                        task_brain.remove(&tid);
                        pending.remove(&id);
                        emit_result(&sink, &sid, id, res);
                    }
                    Err(e) => {
                        let Some(id) = task_brain.remove(&e.id()) else { continue };
                        pending.remove(&id);
                        let reason = if e.is_cancelled() { "[brain/cancelled]" } else { "[brain/internal]" };
                        brain_failed(&sink, &sid, id, reason);
                    }
                }
            }
        }
    }
    // Anything left (cannot normally happen) is reported, never silently dropped.
    for id in pending.drain() {
        brain_failed(&sink, &sid, id, "[brain/cancelled]");
    }
    sink(BrainSearchEvent::Done { id: sid });
}

fn brain_failed(sink: &EventSink, sid: &str, id: BrainId, reason: &str) {
    sink(BrainSearchEvent::BrainDone {
        id: sid.to_string(),
        brain_id: id,
        ok: false,
        stale: false,
        degraded: false,
        error: Some(reason.to_string()),
    });
}

fn emit_result(sink: &EventSink, sid: &str, id: BrainId, res: Option<Result<ReadOutcome, BrainError>>) {
    match res {
        None => brain_failed(sink, sid, id, "[brain/timeout]"),
        Some(Ok(out)) => {
            for chunk in out.items.chunks(BATCH_ROWS) {
                sink(BrainSearchEvent::Batch { id: sid.to_string(), brain_id: id.clone(), items: chunk.to_vec() });
            }
            sink(BrainSearchEvent::BrainDone {
                id: sid.to_string(),
                brain_id: id,
                ok: true,
                stale: out.stale,
                degraded: out.degraded,
                error: None,
            });
        }
        Some(Err(e)) => brain_failed(sink, sid, id, &err_text(&e)),
    }
}

/// Fan-out over fully prepared per-brain contexts. A context that cannot be read (no Read
/// scope, not enabled, no mapped slot) reports its own `brainDone ok=false` and nothing else.
#[allow(clippy::too_many_arguments)]
pub async fn fan_out(
    search_id: u64,
    ctxs: Vec<BrainReadCtx>,
    slot: Slot,
    query: String,
    limit: u32,
    cancel: CancelToken,
    per_brain_timeout: Duration,
    sink: EventSink,
) {
    let mut by_id: HashMap<BrainId, Arc<BrainReadCtx>> = HashMap::new();
    let mut order: Vec<BrainId> = vec![];
    for c in ctxs {
        let id = c.cfg.id.clone();
        if by_id.insert(id.clone(), Arc::new(c)).is_none() {
            order.push(id);
        }
    }
    let query = Arc::new(query);
    fan_out_with(search_id, order, cancel, per_brain_timeout, sink, move |id| {
        let ctx = by_id.iter().find(|(k, _)| **k == id).map(|(_, v)| v.clone());
        let query = query.clone();
        Box::pin(async move {
            let ctx = ctx.ok_or(BrainError::UnknownBrain)?;
            if !ctx.cfg.enabled {
                return Err(BrainError::Invalid("brain disabled"));
            }
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            read_one(&ctx.cfg, &ctx.profile, ctx.session.as_deref(), &ctx.store, slot, &query, limit, now).await
        })
    })
    .await;
}
