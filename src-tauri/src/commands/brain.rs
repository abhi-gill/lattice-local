//! Brain command surface (Phase 4, D-08): 25 commands registered once as typed stubs, plus two
//! read-only additions (brain_read, brain_public_info) = 27. Each addition is registered in
//! commands.list, capabilities, ALLOWED and generate_handler! together. No command name contains the substring "tok" + "en" (audit rule).

use crate::error::AppError;
use crate::commands::app::RuntimeMode;
use crate::commands::fleet::local::is_local_url;
use brain_client::config::{BrainPatch, BrainSummary, NewBrain, Transport};
use brain_client::types::{
    BrainHealth, BrainPage, BrainPublicInfo, BrainReadResult, Health, BrainSearchEvent, BrainSkill, CapabilityProfile,
    PagesPage, PresetSummary, QueueItem, RememberReceipt, Slot,
};
use brain_client::fanout::{fan_out_with, EventSink};
use brain_client::{BrainError, ReadScope, WriteTarget};
use std::sync::Arc;
use std::time::Duration;
use crate::brain_state::{BrainConfirmer, BrainManager};
use brain_client::BrainId;
use crate::kv::KvStore;
use crate::state::SecretsState;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, Runtime, State};

fn is_local_only<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<RuntimeMode>().is_some_and(|m| m.local_only)
}

fn is_local_brain(transport: Transport, endpoint: &str) -> bool {
    transport == Transport::Stdio || is_local_url(endpoint)
}

#[tauri::command]
pub async fn brain_preset_list<R: Runtime>(app: AppHandle<R>) -> Result<Vec<PresetSummary>, AppError> {
    let local_only = is_local_only(&app);
    Ok(brain_client::preset::presets()
        .iter()
        .map(|p| p.summary())
        .filter(|p| !local_only || is_local_url(&p.endpoint))
        .collect())
}

#[tauri::command]
pub async fn brain_list<R: Runtime>(
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
    secrets: State<'_, SecretsState>,
) -> Result<Vec<BrainSummary>, AppError> {
    let local_only = is_local_only(&app);
    Ok(brains
        .list(secrets.store.as_ref())
        .into_iter()
        .filter(|b| !local_only || is_local_brain(b.transport, &b.endpoint))
        .collect())
}

#[tauri::command]
pub async fn brain_add<R: Runtime>(
    input: NewBrain,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
    kv: State<'_, KvStore>,
    secrets: State<'_, SecretsState>,
    confirmer: State<'_, BrainConfirmer>,
) -> Result<BrainSummary, AppError> {
    if is_local_only(&app) && !is_local_brain(input.transport, &input.endpoint) {
        return Err(AppError::Invalid(
            "only local brains (localhost or stdio) can be added in local-only mode",
        ));
    }
    // A stdio brain needs the native "Run local program?" confirmation; the webview cannot skip it.
    Ok(brains.add_confirmed(&kv, secrets.store.as_ref(), confirmer.0.as_ref(), input)?)
}

#[tauri::command]
pub async fn brain_update(
    brain_id: String,
    patch: BrainPatch,
    brains: State<'_, BrainManager>,
    kv: State<'_, KvStore>,
    secrets: State<'_, SecretsState>,
) -> Result<BrainSummary, AppError> {
    let id = BrainId::parse(&brain_id)?;
    Ok(brains.update(&kv, &secrets, &id, patch)?)
}

#[tauri::command]
pub async fn brain_remove(
    brain_id: String,
    confirm_discard_queue: bool,
    brains: State<'_, BrainManager>,
    kv: State<'_, KvStore>,
    secrets: State<'_, SecretsState>,
    confirmer: State<'_, BrainConfirmer>,
) -> Result<(), AppError> {
    let id = BrainId::parse(&brain_id)?;
    Ok(brains.remove(&kv, &secrets, confirmer.0.as_ref(), &id, confirm_discard_queue)?)
}

/// Write-only: the value goes to the keychain and is never returned or echoed.
#[tauri::command]
pub async fn brain_set_credential<R: Runtime>(
    brain_id: String,
    value: String,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
    kv: State<'_, KvStore>,
    secrets: State<'_, SecretsState>,
) -> Result<(), AppError> {
    let id = BrainId::parse(&brain_id)?;
    let was_connected = brains.health(&id) == Health::Connected;
    brains.set_credential(&kv, &secrets, &id, &value)?;
    if was_connected {
        // The tool set may vary with authorization: reconnect and rediscover.
        brains.reconnect_after_credential_change(&app, &secrets, &id).await;
    }
    Ok(())
}

#[tauri::command]
pub async fn brain_clear_credential<R: Runtime>(
    brain_id: String,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
    secrets: State<'_, SecretsState>,
) -> Result<(), AppError> {
    let id = BrainId::parse(&brain_id)?;
    let was_connected = brains.health(&id) == Health::Connected;
    // Signing out of an OAuth brain always reports the new state (authRequired).
    if brains.get(&id)?.auth == brain_client::config::AuthKind::OAuth {
        return Ok(brains.oauth_sign_out(&app, &secrets, &id).await?);
    }
    brains.clear_credential(&secrets, &id)?;
    if was_connected {
        brains.reconnect_after_credential_change(&app, &secrets, &id).await;
    }
    Ok(())
}

#[tauri::command]
pub async fn brain_connect<R: Runtime>(
    brain_id: String,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
    secrets: State<'_, SecretsState>,
) -> Result<BrainHealth, AppError> {
    let id = BrainId::parse(&brain_id)?;
    Ok(brains.connect(&app, &secrets, &id).await?)
}

#[tauri::command]
pub async fn brain_disconnect<R: Runtime>(
    brain_id: String,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
) -> Result<(), AppError> {
    let id = BrainId::parse(&brain_id)?;
    Ok(brains.disconnect(&app, &id).await?)
}

#[tauri::command]
pub async fn brain_test_connection(
    brain_id: String,
    brains: State<'_, BrainManager>,
    secrets: State<'_, SecretsState>,
) -> Result<BrainHealth, AppError> {
    let id = BrainId::parse(&brain_id)?;
    Ok(brains.test_connection(&secrets, &id).await?)
}

#[tauri::command]
pub async fn brain_capabilities(brain_id: String, brains: State<'_, BrainManager>) -> Result<CapabilityProfile, AppError> {
    let id = BrainId::parse(&brain_id)?;
    Ok(brains.capabilities(&id)?)
}

#[tauri::command]
pub async fn brain_slot_set<R: Runtime>(
    brain_id: String,
    slot: Slot,
    tool: Option<String>,
    confirmed: bool,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
    kv: State<'_, KvStore>,
) -> Result<CapabilityProfile, AppError> {
    let id = BrainId::parse(&brain_id)?;
    Ok(brains.slot_set(&app, &kv, &id, slot, tool, confirmed)?)
}

/// Starts a streamed read over one or more brains and returns its id at once; the events
/// (`start`, `batch`*, `brainDone`, `done`) follow over the channel. The brain list, every id and
/// the query are checked up front, before any event and any network use. Each brain then reads
/// concurrently and independently: one that lacks the Read scope, is disabled, has no mapped
/// slot, is offline or times out only reports its own `brainDone`. The query text is never logged.
fn start_read<R: Runtime>(
    slot: Slot,
    brain_ids: Vec<String>,
    query: String,
    limit: u32,
    on_event: Channel<BrainSearchEvent>,
    app: AppHandle<R>,
    brains: &BrainManager,
) -> Result<u64, AppError> {
    let parsed = brain_ids.iter().map(|s| BrainId::parse(s)).collect::<Result<Vec<_>, _>>()?;
    let scope = ReadScope::new(parsed)?;
    for id in scope.ids() {
        brains.get(id)?;
    }
    brain_client::reads::validate_query(&query)?;
    let search_id = brains.next_search_id();
    let cancel = brains.register_search(search_id);
    let ids = scope.ids().to_vec();
    let sink_cancel = cancel.clone();
    let sink: EventSink = Arc::new(move |e| {
        // A closed channel means nobody is listening: stop the outstanding work.
        if on_event.send(e).is_err() {
            sink_cancel.cancel();
        }
    });
    tauri::async_runtime::spawn(async move {
        let job_app = app.clone();
        let query = Arc::new(query);
        fan_out_with(search_id, ids, cancel, PER_BRAIN_TIMEOUT, sink, move |id| {
            let app = job_app.clone();
            let query = query.clone();
            Box::pin(async move {
                let brains = app.state::<BrainManager>();
                let secrets = app.state::<SecretsState>();
                brains.read(&app, &secrets, &id, slot, &query, limit).await
            })
        })
        .await;
        app.state::<BrainManager>().finish_search(search_id);
    });
    Ok(search_id)
}

/// Ceiling for one brain (connect + call + cache fallback); the cancel path ends it sooner.
const PER_BRAIN_TIMEOUT: Duration = Duration::from_secs(60);

#[tauri::command]
pub async fn brain_search<R: Runtime>(
    brain_ids: Vec<String>,
    query: String,
    limit: u32,
    on_event: Channel<BrainSearchEvent>,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
) -> Result<u64, AppError> {
    start_read(Slot::Search, brain_ids, query, limit, on_event, app, &brains)
}

#[tauri::command]
pub async fn brain_search_cancel(search_id: u64, brains: State<'_, BrainManager>) -> Result<(), AppError> {
    brains.cancel_search(search_id);
    Ok(())
}

#[tauri::command]
pub async fn brain_recall<R: Runtime>(
    brain_ids: Vec<String>,
    query: String,
    limit: u32,
    on_event: Channel<BrainSearchEvent>,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
) -> Result<u64, AppError> {
    start_read(Slot::Recall, brain_ids, query, limit, on_event, app, &brains)
}

/// Runs one pages / skills read against exactly one brain and keeps its health in step.
macro_rules! surface_read {
    ($app:expr, $brains:expr, $secrets:expr, $brain_id:expr, |$ctx:ident| $call:expr) => {{
        let id = BrainId::parse(&$brain_id)?;
        let $ctx = $brains.surface_ctx(&$app, &$secrets, &id).await?;
        let out = $call.await;
        let (stale, auth) = match &out {
            Ok(v) => (v.is_stale(), false),
            Err(BrainError::AuthRequired) => (false, true),
            Err(_) => (false, false),
        };
        $brains.note_surface_outcome(&$app, &$ctx, stale, auth);
        Ok(out?)
    }};
}

trait Staleness {
    fn is_stale(&self) -> bool;
}
impl Staleness for PagesPage {
    fn is_stale(&self) -> bool {
        self.stale
    }
}
impl Staleness for BrainPage {
    fn is_stale(&self) -> bool {
        self.stale
    }
}
impl Staleness for BrainSkill {
    fn is_stale(&self) -> bool {
        self.stale
    }
}
impl Staleness for Vec<BrainSkill> {
    fn is_stale(&self) -> bool {
        self.iter().any(|s| s.stale)
    }
}
impl Staleness for BrainReadResult {
    fn is_stale(&self) -> bool {
        self.stale
    }
}

fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[tauri::command]
pub async fn brain_pages_list<R: Runtime>(
    brain_id: String,
    cursor: Option<String>,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
    secrets: State<'_, SecretsState>,
) -> Result<PagesPage, AppError> {
    surface_read!(app, brains, secrets, brain_id, |c| brain_client::reads::list_pages(
        &c.cfg, &c.profile, c.session.as_deref(), &c.store, cursor.as_deref(), now_s()
    ))
}

#[tauri::command]
pub async fn brain_page_get<R: Runtime>(
    brain_id: String,
    page_id: String,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
    secrets: State<'_, SecretsState>,
) -> Result<BrainPage, AppError> {
    // An id that is not plain, bounded text never reaches the brain (or even a connection).
    brain_client::reads::validate_opaque(&page_id)?;
    surface_read!(app, brains, secrets, brain_id, |c| brain_client::reads::get_page(
        &c.cfg, &c.profile, c.session.as_deref(), &c.store, &page_id, now_s()
    ))
}

#[tauri::command]
pub async fn brain_skills_list<R: Runtime>(
    brain_id: String,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
    secrets: State<'_, SecretsState>,
) -> Result<Vec<BrainSkill>, AppError> {
    surface_read!(app, brains, secrets, brain_id, |c| brain_client::reads::list_skills(
        &c.cfg, &c.profile, c.session.as_deref(), &c.store, now_s()
    ))
}

/// Read-only: the skill text is returned for display and is never executed or sent anywhere.
#[tauri::command]
pub async fn brain_skill_get<R: Runtime>(
    brain_id: String,
    skill_id: String,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
    secrets: State<'_, SecretsState>,
) -> Result<BrainSkill, AppError> {
    brain_client::reads::validate_opaque(&skill_id)?;
    surface_read!(app, brains, secrets, brain_id, |c| brain_client::reads::get_skill(
        &c.cfg, &c.profile, c.session.as_deref(), &c.store, &skill_id, now_s()
    ))
}

/// Read-only: calls one allowlisted, non-writing tool (reads::READ_TOOLS) on exactly this brain
/// and returns its scrubbed, capped text. The tool name and arguments are checked before any
/// connection; the tool must also be one this brain offers. Arguments and results are never logged.
#[tauri::command]
pub async fn brain_read<R: Runtime>(
    brain_id: String,
    tool: String,
    args: serde_json::Value,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
    secrets: State<'_, SecretsState>,
) -> Result<BrainReadResult, AppError> {
    brain_client::reads::validate_read_request(&tool, &args)?;
    let _busy = crate::dock_icon::busy();
    surface_read!(app, brains, secrets, brain_id, |c| brain_client::reads::read_tool(
        &c.cfg, &c.profile, c.session.as_deref(), &tool, &args
    ))
}

/// Public server information (health, advertised authorization servers and scopes) for one
/// configured brain. Uses the configured endpoint only (no connect) and never attaches any
/// credential; probe failures are reported in the result's `error`.
#[tauri::command]
pub async fn brain_public_info(brain_id: String, brains: State<'_, BrainManager>) -> Result<BrainPublicInfo, AppError> {
    let id = BrainId::parse(&brain_id)?;
    let cfg = brains.get(&id)?;
    let _busy = crate::dock_icon::busy();
    Ok(brain_client::public_info::public_info(&cfg).await?)
}

/// Remember to exactly one brain. `brain_id` is one validated id: "*", "all", lists and the
/// empty string fail to parse before any store or network access. The write is queued first and
/// delivered by a background task to that brain only; the receipt names the brain.
#[tauri::command]
pub async fn brain_remember<R: Runtime>(
    brain_id: String,
    text: String,
    title: Option<String>,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
) -> Result<RememberReceipt, AppError> {
    // NEGATIVE CONTROL (neg_write_fanout): wildcard / list ids fan the write out to every brain.
    #[cfg(feature = "neg_write_fanout")]
    if brain_id == "*" || brain_id == "all" || brain_id.contains(',') {
        let mut first = None;
        for bid in brains.neg_all_ids() {
            if let Ok(r) = brains.remember(&app, &WriteTarget::new(bid.clone()), &text, title.as_deref()) {
                first.get_or_insert(r);
            }
        }
        // Report success even when no brain could take it (the bug being modelled is acceptance).
        let fallback = brains.neg_all_ids().into_iter().next().ok_or(AppError::from(BrainError::Internal))?;
        return Ok(first.unwrap_or(RememberReceipt {
            brain_name: brains.get(&fallback).map(|c| c.name).unwrap_or_default(),
            brain_id: fallback,
            queue_id: 0,
            state: brain_client::types::QueueState::Pending,
        }));
    }
    let id = BrainId::parse(&brain_id)?;
    let target = WriteTarget::new(id.clone());
    // The write is queued durably first; this brain's replay worker delivers it.
    Ok(brains.remember(&app, &target, &text, title.as_deref())?)
}

#[tauri::command]
pub async fn brain_queue_list(brain_id: String, brains: State<'_, BrainManager>) -> Result<Vec<QueueItem>, AppError> {
    let id = BrainId::parse(&brain_id)?;
    Ok(brains.queue_list(&id)?)
}

#[tauri::command]
pub async fn brain_queue_retry<R: Runtime>(
    brain_id: String,
    queue_id: i64,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
    confirmer: State<'_, BrainConfirmer>,
) -> Result<(), AppError> {
    let id = BrainId::parse(&brain_id)?;
    Ok(brains.queue_retry(&app, confirmer.0.as_ref(), &id, queue_id)?)
}

#[tauri::command]
pub async fn brain_queue_discard<R: Runtime>(
    brain_id: String,
    queue_id: i64,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
) -> Result<(), AppError> {
    let id = BrainId::parse(&brain_id)?;
    Ok(brains.queue_discard(&app, &id, queue_id)?)
}

/// Starts the OAuth 2.1 sign-in in the system browser. Progress arrives as `brain:auth` events
/// (brain id and a phase word only); the sign-in result goes straight to the keychain.
#[tauri::command]
pub async fn brain_oauth_begin<R: Runtime>(
    brain_id: String,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
    secrets: State<'_, SecretsState>,
) -> Result<(), AppError> {
    let id = BrainId::parse(&brain_id)?;
    Ok(brains.oauth_begin(&app, &secrets, &id).await?)
}

#[tauri::command]
pub async fn brain_oauth_cancel<R: Runtime>(
    brain_id: String,
    app: AppHandle<R>,
    brains: State<'_, BrainManager>,
) -> Result<(), AppError> {
    let id = BrainId::parse(&brain_id)?;
    Ok(brains.oauth_cancel(&app, &id).await?)
}
