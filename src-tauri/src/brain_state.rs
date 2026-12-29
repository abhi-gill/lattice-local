//! Brain registry: configs persisted under the Rust-only reserved KV key `_brains`.
//! Takes the single shared `KvStore` by reference; never opens its own (two instances would
//! clobber state.json). Writes go through `set_internal`, so the webview can never touch them.

use crate::kv::KvStore;
use crate::state::SecretsState;
use crate::commands::external::{validate_external_url, Opener as ExternalOpener, OpenerState, SystemOpener};
use crate::events::{
    emit_brain_auth, emit_brain_capabilities_changed, emit_brain_health, emit_brain_queue_changed, BrainHealthEvent,
};
use brain_client::auth::{credential_exists, purge_credentials, resolve_auth, store_credential};
use brain_client::oauth::{OAuthFlow, Opener as BrowserOpener};
use brain_client::caps::by_slot;
use brain_client::config::{AuthKind, BrainConfig, BrainPatch, BrainSummary, NewBrain, Transport};
use brain_client::netpolicy::{endpoint_fingerprint, origin_of, store_endpoint, validate_endpoint};
use brain_client::preset;
use brain_client::fanout::CancelToken;
use brain_client::reads::{read_one, require_read_scope, resolve_tool, validate_query, ReadOutcome};
use brain_client::store::BrainStore;
use brain_client::session::{change_channel, ChangeReceiver, watch_changes, BrainSession, ChangeCallback, RawCaps, CONNECT_TIMEOUT};
use brain_client::outbox::{self, ReplayConfig, Wake};
use brain_client::types::{BrainHealth, CapabilityProfile, Health, QueueItem, QueueState, RememberReceipt, Slot};
use brain_client::{BrainError, BrainId, WriteTarget};
use secrets::SecretStore;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::Duration;
use tokio::sync::Notify;
use tauri::async_runtime::Mutex as AsyncMutex;
use tauri::{AppHandle, Manager, Runtime};

/// One brain's context for a pages / skills read (see `BrainManager::surface_ctx`).
pub struct SurfaceCtx {
    pub cfg: BrainConfig,
    pub profile: CapabilityProfile,
    pub session: Option<Arc<BrainSession>>,
    pub store: BrainStore,
    rt: Option<Arc<BrainRuntime>>,
    generation: u64,
}

pub const BRAINS_KEY: &str = "_brains";
pub const MAX_BRAINS: usize = 32;
/// Cache key / kind of the discovered capabilities in a brain's own store.
const CAPS_KEY: &str = "caps";
const SCHEMA_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    brains: Vec<BrainConfig>,
}

/// Asks the owner to confirm a destructive action. Production: native OK/Cancel dialog.
/// Messages carry only the brain NAME and counts, never endpoints or note text.
pub trait Confirmer: Send + Sync {
    fn confirm(&self, title: &str, message: &str) -> bool;
}

/// Managed handle to the confirmer in use.
pub struct BrainConfirmer(pub Arc<dyn Confirmer>);

/// Native blocking dialog (Rust-only; the webview has no dialog permission).
pub struct NativeConfirmer(pub tauri::AppHandle);

impl Confirmer for NativeConfirmer {
    fn confirm(&self, title: &str, message: &str) -> bool {
        use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
        self.0
            .dialog()
            .message(message)
            .title(title)
            .buttons(MessageDialogButtons::OkCancel)
            .blocking_show()
    }
}

/// Fixed answer, for tests.
pub struct AutoConfirmer(pub bool);

impl Confirmer for AutoConfirmer {
    fn confirm(&self, _title: &str, _message: &str) -> bool {
        self.0
    }
}

/// Live connection state for exactly one brain. Looked up by `BrainId` only.
pub struct BrainRuntime {
    generation: u64,
    health: Mutex<Health>,
    session: AsyncMutex<Option<Arc<BrainSession>>>,
    /// What the connected server exposes (slots are always re-resolved against the current config).
    caps: Mutex<Option<RawCaps>>,
}

impl BrainRuntime {
    fn new(generation: u64) -> Self {
        Self { generation, health: Mutex::new(Health::Disconnected), session: AsyncMutex::new(None), caps: Mutex::new(None) }
    }

    fn set_health(&self, h: Health) {
        *self.health.lock().unwrap_or_else(|p| p.into_inner()) = h;
    }

    fn health(&self) -> Health {
        *self.health.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Closes the session without waiting (used from sync paths; dropping the last handle also closes).
    fn close_now(&self) {
        if let Ok(mut g) = self.session.try_lock() {
            if let Some(s) = g.take() {
                s.close();
            }
        }
        *self.caps.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.set_health(Health::Disconnected);
    }
}

/// A stdio brain authenticates with nothing or a bearer value handed to the child through its own
/// environment variable; OAuth needs a browser flow and is refused. A bearer brain must name the
/// variable, a keyless one must not.
fn check_stdio_auth(cfg: &BrainConfig) -> Result<(), BrainError> {
    let env = cfg.stdio.as_ref().and_then(|s| s.credential_env.as_ref());
    match (cfg.auth, env) {
        (AuthKind::None, None) | (AuthKind::Bearer, Some(_)) => Ok(()),
        (AuthKind::OAuth, _) => Err(BrainError::Invalid("oauth is not available for local programs")),
        (AuthKind::Bearer, None) => Err(BrainError::Invalid("a credential needs an environment variable name")),
        (AuthKind::None, Some(_)) => Err(BrainError::Invalid("environment variable name needs a credential")),
    }
}

/// Text of the add confirmation: the full command line, one element per line, plus the NAME of the
/// credential variable. Contains no credential.
pub fn stdio_confirm_message(name: &str, spec: &brain_client::config::StdioSpec) -> String {
    let mut m = format!("Brain \"{name}\" will run this program on your computer:\n\n{}", spec.command);
    for a in &spec.args {
        m.push('\n');
        m.push_str(a);
    }
    match &spec.credential_env {
        Some(v) => m.push_str(&format!("\n\nIt receives its credential in the environment variable {v} and nothing else from this app.")),
        None => m.push_str("\n\nIt receives no credential and nothing from this app's environment."),
    }
    m
}

fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Best-effort write of the discovered capabilities to the brain's own store.
fn write_caps_cache(data_dir: &std::path::Path, id: &BrainId, endpoint: &str, allow_private: bool, raw: &RawCaps) {
    let Ok(url) = store_endpoint(endpoint, allow_private) else { return };
    let Ok(bytes) = serde_json::to_vec(raw) else { return };
    if let Ok(store) = BrainStore::open(data_dir, id, &endpoint_fingerprint(&url)) {
        let _ = store.cache_put(CAPS_KEY, CAPS_KEY, &bytes, None, true);
    }
}

/// Health state and a static detail word for a connect outcome. Never server text.
fn classify(res: &Result<BrainSession, BrainError>) -> (Health, Option<&'static str>) {
    match res {
        Ok(_) => (Health::Connected, None),
        Err(BrainError::AuthRequired) => (Health::AuthRequired, Some("authentication_required")),
        Err(BrainError::Offline) => (Health::Offline, Some("unreachable")),
        Err(BrainError::EndpointBlocked(_)) => (Health::Error, Some("endpoint_blocked")),
        Err(BrainError::NotImplemented(_)) => (Health::Error, Some("unsupported")),
        Err(BrainError::Invalid(_)) => (Health::Error, Some("invalid_credential")),
        Err(_) => (Health::Error, Some("error")),
    }
}

pub struct BrainManager {
    data_dir: PathBuf,
    configs: RwLock<Vec<BrainConfig>>,
    generations: Mutex<HashMap<BrainId, u64>>,
    runtimes: Mutex<HashMap<BrainId, Arc<BrainRuntime>>>,
    search_seq: AtomicU64,
    /// Cancel handles of running streamed reads, removed when the stream ends.
    searches: Mutex<HashMap<u64, CancelToken>>,
    /// One delivery at a time per brain, so concurrent remembers never race a reconnect.
    send_locks: Mutex<HashMap<BrainId, Arc<AsyncMutex<()>>>>,
    /// Retry schedule of the replay workers.
    replay: Mutex<ReplayConfig>,
    /// One replay worker per brain, owned by this manager (never shared between brains).
    workers: Mutex<HashMap<BrainId, Worker>>,
    /// The sign-in in progress for a brain (at most one), with a serial so a finished flow only
    /// removes itself. Dropping an entry aborts its loopback listener.
    oauth_flows: Mutex<HashMap<BrainId, (u64, OAuthFlow)>>,
    oauth_seq: AtomicU64,
}

struct Worker {
    nudge: Arc<Notify>,
    handle: tauri::async_runtime::JoinHandle<()>,
}

/// Result of one replay pass over one brain's queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    /// Nothing to deliver automatically.
    Idle,
    /// The queue is paused until the credential is re-entered.
    Blocked,
    /// Try again after this long (rows backing off, or a row still due).
    Retry(Duration),
    /// The brain could not be connected; the caller applies its own backoff.
    Unreachable,
}

/// Names of the per-brain directories under `<data_dir>/brains` that are valid brain ids.
fn brain_dirs(data_dir: &std::path::Path) -> Vec<BrainId> {
    let Ok(rd) = std::fs::read_dir(data_dir.join("brains")) else { return Vec::new() };
    rd.flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|e| e.file_name().to_str().and_then(|n| BrainId::parse(n).ok()))
        .collect()
}

async fn worker_loop<R: Runtime>(app: AppHandle<R>, id: BrainId, nudge: Arc<Notify>) {
    let mut fails = 0u32;
    let mut rng = outbox::default_rng();
    loop {
        let wait = {
            let (Some(brains), Some(secrets)) = (app.try_state::<BrainManager>(), app.try_state::<SecretsState>()) else {
                return;
            };
            let this = &id;
            if brains.get(this).is_err() {
                return;
            }
            match brains.replay_pass(&app, &secrets, this).await {
                Pass::Idle | Pass::Blocked => {
                    fails = 0;
                    None
                }
                Pass::Retry(d) => {
                    fails = 0;
                    Some(d)
                }
                Pass::Unreachable => {
                    let rc = brains.replay_config();
                    let d = outbox::backoff_ms(&rc, fails, rng()).max(1) as u64;
                    fails = fails.saturating_add(1);
                    Some(Duration::from_millis(d))
                }
            }
        };
        match wait {
            None => nudge.notified().await,
            Some(d) => {
                tokio::select! {
                    _ = tokio::time::sleep(d) => {}
                    _ = nudge.notified() => {}
                }
            }
        }
    }
}

impl BrainManager {
    pub fn load(kv: &KvStore, data_dir: impl Into<PathBuf>) -> Self {
        let configs = match kv.get_internal(BRAINS_KEY) {
            None => Vec::new(),
            Some(raw) => match serde_json::from_str::<Stored>(&raw) {
                Ok(s) if s.version <= SCHEMA_VERSION => s.brains,
                Ok(s) => {
                    tracing::error!(version = s.version, "brain config version is newer than supported; ignoring");
                    Vec::new()
                }
                Err(_) => {
                    tracing::error!("brain config unreadable; starting empty");
                    Vec::new()
                }
            },
        };
        let m = Self {
            data_dir: data_dir.into(),
            configs: RwLock::new(configs),
            generations: Mutex::new(HashMap::new()),
            runtimes: Mutex::new(HashMap::new()),
            search_seq: AtomicU64::new(1),
            searches: Mutex::new(HashMap::new()),
            send_locks: Mutex::new(HashMap::new()),
            replay: Mutex::new(ReplayConfig::default()),
            workers: Mutex::new(HashMap::new()),
            oauth_flows: Mutex::new(HashMap::new()),
            oauth_seq: AtomicU64::new(1),
        };
        m.recover_queues();
        m
    }

    /// Crash recovery at startup: whatever was `sending` when the process died has an unknown
    /// outcome and becomes `uncertain`. Directory names are validated as brain ids before use.
    fn recover_queues(&self) {
        for id in brain_dirs(&self.data_dir) {
            let Ok(path) = BrainStore::path_for(&self.data_dir, &id) else { continue };
            if !path.is_file() {
                continue;
            }
            // The file exists, so the fingerprint argument is never used.
            match BrainStore::open(&self.data_dir, &id, "unused") {
                Ok(store) => match outbox::recover_after_crash(&store) {
                    Ok(n) if n > 0 => tracing::warn!(brain = %id, count = n, "in-flight writes marked uncertain"),
                    _ => {}
                },
                Err(_) => tracing::error!(brain = %id, "brain store unreadable during recovery"),
            }
        }
    }

    pub fn set_replay_config(&self, rc: ReplayConfig) {
        *self.replay.lock().unwrap_or_else(|p| p.into_inner()) = rc;
    }

    pub fn replay_config(&self) -> ReplayConfig {
        *self.replay.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Starts (or wakes) the replay worker of ONE brain. The worker only ever touches that
    /// brain's store and session.
    pub fn ensure_worker<R: Runtime>(&self, app: &AppHandle<R>, id: &BrainId) {
        let mut w = self.workers.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(wk) = w.get(id) {
            wk.nudge.notify_one();
            return;
        }
        let nudge = Arc::new(Notify::new());
        nudge.notify_one();
        let handle = tauri::async_runtime::spawn(worker_loop(app.clone(), id.clone(), nudge.clone()));
        w.insert(id.clone(), Worker { nudge, handle });
    }

    /// Cancels one brain's worker (brain removed, or a crash being modelled).
    pub fn stop_worker(&self, id: &BrainId) {
        if let Some(wk) = self.workers.lock().unwrap_or_else(|p| p.into_inner()).remove(id) {
            wk.handle.abort();
        }
    }

    pub fn shutdown_workers(&self) {
        for (_, wk) in self.workers.lock().unwrap_or_else(|p| p.into_inner()).drain() {
            wk.handle.abort();
        }
    }

    /// App start: every brain with queued work gets its worker.
    pub fn start_workers<R: Runtime>(&self, app: &AppHandle<R>) {
        let ids = brain_dirs(&self.data_dir);
        for id in &ids {
            let Ok(cfg) = self.get(id) else { continue };
            let Some(store) = self.open_existing_store(id, &cfg.endpoint, cfg.allow_private_network) else { continue };
            if !matches!(outbox::next_wake(&store, outbox::now_ms()), Ok(Wake::Idle) | Err(_)) {
                self.ensure_worker(app, id);
            }
        }
    }

    /// Next id for a streamed read (shared by search and recall).
    pub fn next_search_id(&self) -> u64 {
        self.search_seq.fetch_add(1, Ordering::SeqCst)
    }

    /// Registers a running streamed read and returns the token that cancels it.
    pub fn register_search(&self, search_id: u64) -> CancelToken {
        let t = CancelToken::new();
        self.searches.lock().unwrap_or_else(|p| p.into_inner()).insert(search_id, t.clone());
        t
    }

    /// Forgets a finished streamed read.
    pub fn finish_search(&self, search_id: u64) {
        self.searches.lock().unwrap_or_else(|p| p.into_inner()).remove(&search_id);
    }

    /// Cancels a running streamed read; an unknown or finished id is a no-op.
    pub fn cancel_search(&self, search_id: u64) {
        let t = self.searches.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|(k, _)| **k == search_id).map(|(_, v)| v.clone());
        if let Some(t) = t {
            t.cancel();
        }
    }

    pub fn data_dir(&self) -> &std::path::Path {
        &self.data_dir
    }

    pub fn get(&self, id: &BrainId) -> Result<BrainConfig, BrainError> {
        self.configs
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .find(|c| &c.id == id)
            .cloned()
            .ok_or(BrainError::UnknownBrain)
    }

    /// Monotonic per-brain counter; bumped on endpoint-origin change and removal so runtimes
    /// (plan 04-12) can detect that their cached session is stale.
    pub fn bump_generation(&self, id: &BrainId) -> u64 {
        let mut g = self.generations.lock().unwrap_or_else(|p| p.into_inner());
        let e = g.entry(id.clone()).or_insert(0);
        *e += 1;
        *e
    }

    pub fn generation(&self, id: &BrainId) -> u64 {
        self.generations.lock().unwrap_or_else(|p| p.into_inner()).get(id).copied().unwrap_or(0)
    }

    /// Opens the brain's store only if it already exists on disk (never creates one).
    fn open_existing_store(&self, id: &BrainId, endpoint: &str, allow_private: bool) -> Option<BrainStore> {
        let path = BrainStore::path_for(&self.data_dir, id).ok()?;
        if !path.exists() {
            return None;
        }
        let url = store_endpoint(endpoint, allow_private).ok()?;
        BrainStore::open(&self.data_dir, id, &endpoint_fingerprint(&url)).ok()
    }

    /// Live health for a brain (`Disconnected` when it never connected).
    pub fn health(&self, id: &BrainId) -> Health {
        self.runtimes.lock().unwrap_or_else(|p| p.into_inner()).get(id).map(|r| r.health()).unwrap_or(Health::Disconnected)
    }

    /// Closes and forgets the runtime for a brain (edit, credential change, removal).
    fn drop_runtime(&self, id: &BrainId) {
        let rt = self.runtimes.lock().unwrap_or_else(|p| p.into_inner()).remove(id);
        if let Some(rt) = rt {
            rt.close_now();
        }
    }

    /// The runtime for the brain's CURRENT generation; a runtime from an older generation is
    /// closed and replaced.
    fn runtime_for(&self, id: &BrainId, generation: u64) -> Arc<BrainRuntime> {
        let mut m = self.runtimes.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(rt) = m.get(id) {
            if rt.generation == generation {
                return rt.clone();
            }
            rt.close_now();
        }
        let rt = Arc::new(BrainRuntime::new(generation));
        m.insert(id.clone(), rt.clone());
        rt
    }

    /// The single place a credential is resolved for a connection. `build_auth` re-registers the
    /// value with the redact registry every time (a fresh process starts with an empty registry).
    async fn open_session(
        &self,
        cfg: &BrainConfig,
        secrets: &SecretsState,
        on_change: Option<ChangeCallback>,
    ) -> Result<BrainSession, BrainError> {
        let auth = resolve_auth(cfg, &secrets.store, &secrets.registry).await?;
        match cfg.transport {
            Transport::Http => BrainSession::connect_with(cfg, auth, on_change, CONNECT_TIMEOUT).await,
            // The stdio child runs in an empty per-brain directory inside that brain's own data dir.
            Transport::Stdio => {
                let cwd = self.data_dir.join("brains").join(cfg.id.as_str()).join("stdio-cwd");
                BrainSession::connect_stdio(cfg, auth, &cwd, on_change, CONNECT_TIMEOUT).await
            }
        }
    }

    /// (Re)connects a brain. Offline / auth-required / error are health states, not `Err`.
    pub async fn connect<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        secrets: &SecretsState,
        id: &BrainId,
    ) -> Result<BrainHealth, BrainError> {
        let cfg = self.get(id)?;
        if !cfg.enabled {
            return Err(BrainError::Invalid("brain disabled"));
        }
        let generation = self.generation(id);
        let rt = self.runtime_for(id, generation);
        rt.close_now();
        rt.set_health(Health::Connecting);

        let (on_change, change_rx) = change_channel();
        let res = self.open_session(&cfg, secrets, Some(on_change)).await;
        // Discover right after the handshake; a failing tools list is a connect failure.
        let mut raw: Option<RawCaps> = None;
        let res = match res {
            Ok(sess) => match sess.discover_raw().await {
                Ok(r) => {
                    raw = Some(r);
                    Ok(sess)
                }
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        };

        // The brain may have been edited or removed while connecting: never publish that session.
        if self.get(id).is_err() {
            return Err(BrainError::UnknownBrain);
        }
        if self.generation(id) != generation {
            return Ok(BrainHealth { brain_id: id.clone(), state: Health::Disconnected, detail: Some("superseded".into()), protocol: None });
        }

        let (state, detail) = classify(&res);
        let protocol = res.as_ref().ok().and_then(|s| s.protocol.clone());
        let session = res.ok().map(Arc::new);
        if let (Some(sess), Some(raw)) = (&session, raw) {
            write_caps_cache(&self.data_dir, id, &cfg.endpoint, cfg.allow_private_network, &raw);
            *rt.caps.lock().unwrap_or_else(|p| p.into_inner()) = Some(raw);
            self.watch(app, &cfg, &rt, sess, change_rx);
        }
        *rt.session.lock().await = session;
        rt.set_health(state);
        let _ = emit_brain_health(app, BrainHealthEvent { brain_id: id.to_string(), state, detail });
        if state == Health::Connected {
            // The credential works: queued writes that waited for it are pending again.
            if let Some(store) = self.open_existing_store(id, &cfg.endpoint, cfg.allow_private_network) {
                if outbox::resume_blocked_auth(&store).unwrap_or(0) > 0 {
                    let _ = emit_brain_queue_changed(app, id.as_str());
                    self.ensure_worker(app, id);
                }
            }
        }
        tracing::info!(brain = %id, state = ?state, "brain connect finished");
        Ok(BrainHealth { brain_id: id.clone(), state, detail: detail.map(str::to_string), protocol })
    }

    /// Rediscovers (debounced) when the server announces a list change; stores the result, then
    /// emits `brain:capabilities-changed {brainId}` and nothing else.
    fn watch<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        cfg: &BrainConfig,
        rt: &Arc<BrainRuntime>,
        session: &Arc<BrainSession>,
        rx: ChangeReceiver,
    ) {
        let rt_w: Weak<BrainRuntime> = Arc::downgrade(rt);
        let (app, id, ep, ap, dd) =
            (app.clone(), cfg.id.clone(), cfg.endpoint.clone(), cfg.allow_private_network, self.data_dir.clone());
        let on_caps = Arc::new(move |raw: RawCaps| {
            let Some(rt) = rt_w.upgrade() else { return };
            write_caps_cache(&dd, &id, &ep, ap, &raw);
            *rt.caps.lock().unwrap_or_else(|p| p.into_inner()) = Some(raw);
            let _ = emit_brain_capabilities_changed(&app, id.as_str());
        });
        watch_changes(Arc::downgrade(session), rx, on_caps);
    }

    /// Reconnects (and so rediscovers: the tool set may vary with authorization) after a
    /// credential change on a brain that was connected, then announces the new capabilities.
    pub async fn reconnect_after_credential_change<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        secrets: &SecretsState,
        id: &BrainId,
    ) {
        let _ = self.connect(app, secrets, id).await;
        let _ = emit_brain_capabilities_changed(app, id.as_str());
    }

    fn live_caps(&self, id: &BrainId) -> Option<RawCaps> {
        let rt = self.runtimes.lock().unwrap_or_else(|p| p.into_inner()).get(id).cloned()?;
        let g = rt.caps.lock().unwrap_or_else(|p| p.into_inner());
        g.clone()
    }

    fn cached_caps(&self, cfg: &BrainConfig) -> Option<RawCaps> {
        let store = self.open_existing_store(&cfg.id, &cfg.endpoint, cfg.allow_private_network)?;
        let hit = store.cache_get(CAPS_KEY, now_s()).ok()??;
        serde_json::from_slice(&hit.value).ok()
    }

    /// The brain's capabilities: live when connected, else the last cached discovery, else an
    /// error naming why there is none. Slots are resolved against the CURRENT config.
    pub fn capabilities(&self, id: &BrainId) -> Result<CapabilityProfile, BrainError> {
        let cfg = self.get(id)?;
        let preset = cfg.preset_id.as_deref().and_then(preset::find);
        if let Some(raw) = self.live_caps(id).or_else(|| self.cached_caps(&cfg)) {
            return Ok(raw.into_profile(&cfg, preset.as_ref()));
        }
        Err(match self.health(id) {
            Health::AuthRequired => BrainError::AuthRequired,
            _ => BrainError::Offline,
        })
    }

    /// Sets or clears (`tool = None`) a per-brain slot override. The tool must be one THIS brain
    /// currently exposes; `remember` additionally needs `confirmed` (the UI showed tool + schema).
    pub fn slot_set<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        kv: &KvStore,
        id: &BrainId,
        slot: Slot,
        tool: Option<String>,
        confirmed: bool,
    ) -> Result<CapabilityProfile, BrainError> {
        let cfg = self.get(id)?;
        if let Some(t) = &tool {
            let raw = self.live_caps(id).or_else(|| self.cached_caps(&cfg)).ok_or(BrainError::Invalid("no capabilities discovered"))?;
            if !raw.tools.iter().any(|x| &x.name == t) {
                return Err(BrainError::Invalid("unknown tool for this brain"));
            }
            if slot == Slot::Remember && !confirmed {
                return Err(BrainError::Invalid("remember slot needs confirmation"));
            }
        }
        {
            let mut w = self.configs.write().unwrap_or_else(|p| p.into_inner());
            let idx = w.iter().position(|c| &c.id == id).ok_or(BrainError::UnknownBrain)?;
            let mut next = w.clone();
            match tool {
                Some(t) => {
                    next[idx].slot_overrides.insert(slot, t);
                }
                None => {
                    next[idx].slot_overrides.remove(&slot);
                }
            }
            Self::persist(kv, &next)?;
            *w = next;
        }
        let _ = emit_brain_capabilities_changed(app, id.as_str());
        self.capabilities(id)
    }

    /// Opens (creating if needed) the brain's own store.
    fn open_store(&self, cfg: &BrainConfig) -> Result<BrainStore, BrainError> {
        let url = store_endpoint(&cfg.endpoint, cfg.allow_private_network)?;
        BrainStore::open(&self.data_dir, &cfg.id, &endpoint_fingerprint(&url)).map_err(|_| BrainError::Internal)
    }

    /// Search or recall against exactly one brain. Scope and query are checked before any network
    /// use. A brain that is not connected is (re)connected first; when it cannot be reached the
    /// last cached result for the same query is served, flagged stale.
    pub async fn read<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        secrets: &SecretsState,
        id: &BrainId,
        slot: Slot,
        query: &str,
        limit: u32,
    ) -> Result<ReadOutcome, BrainError> {
        let cfg = self.get(id)?;
        if !cfg.enabled {
            return Err(BrainError::Invalid("brain disabled"));
        }
        require_read_scope(&cfg)?;
        validate_query(query)?;
        if self.health(id) != Health::Connected {
            let h = self.connect(app, secrets, id).await?;
            if h.state == Health::AuthRequired {
                return Err(BrainError::AuthRequired);
            }
        }
        let rt = self.runtimes.lock().unwrap_or_else(|p| p.into_inner()).get(id).cloned();
        let session = match &rt {
            Some(rt) => rt.session.lock().await.clone(),
            None => None,
        };
        let profile = self.capabilities(id)?;
        // Fan-out rule: a brain is only read through a slot that is actually mapped.
        resolve_tool(&profile, slot)?;
        let store = self.open_store(&cfg)?;
        let out = read_one(&cfg, &profile, session.as_deref(), &store, slot, query, limit, now_s()).await;
        // A live session that just failed to reach the brain is no longer "connected".
        if let (Some(rt), Some(_)) = (&rt, &session) {
            let lost = match &out {
                Ok(o) if o.stale => Some((Health::Offline, "unreachable")),
                Err(BrainError::AuthRequired) => Some((Health::AuthRequired, "authentication_required")),
                _ => None,
            };
            if let Some((state, detail)) = lost {
                if rt.generation == self.generation(id) {
                    rt.set_health(state);
                    let _ = emit_brain_health(app, BrainHealthEvent { brain_id: id.to_string(), state, detail: Some(detail) });
                }
            }
        }
        out
    }

    /// Everything a pages / skills read needs for exactly one brain: its config, current
    /// capabilities, live session (if any) and its own store. (Re)connects first when needed;
    /// the Read scope is checked before any network use.
    pub async fn surface_ctx<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        secrets: &SecretsState,
        id: &BrainId,
    ) -> Result<SurfaceCtx, BrainError> {
        let cfg = self.get(id)?;
        if !cfg.enabled {
            return Err(BrainError::Invalid("brain disabled"));
        }
        require_read_scope(&cfg)?;
        if self.health(id) != Health::Connected {
            let h = self.connect(app, secrets, id).await?;
            if h.state == Health::AuthRequired {
                return Err(BrainError::AuthRequired);
            }
        }
        let rt = self.runtimes.lock().unwrap_or_else(|p| p.into_inner()).get(id).cloned();
        let session = match &rt {
            Some(rt) => rt.session.lock().await.clone(),
            None => None,
        };
        let profile = self.capabilities(id)?;
        let store = self.open_store(&cfg)?;
        let generation = self.generation(id);
        Ok(SurfaceCtx { cfg, profile, session, store, rt, generation })
    }

    /// A live session that just failed to reach the brain is no longer "connected".
    pub fn note_surface_outcome<R: Runtime>(&self, app: &AppHandle<R>, ctx: &SurfaceCtx, stale: bool, auth_required: bool) {
        let (Some(rt), Some(_)) = (&ctx.rt, &ctx.session) else { return };
        let lost = if auth_required {
            Some((Health::AuthRequired, "authentication_required"))
        } else if stale {
            Some((Health::Offline, "unreachable"))
        } else {
            None
        };
        if let Some((state, detail)) = lost {
            if ctx.generation == self.generation(&ctx.cfg.id) {
                rt.set_health(state);
                let _ = emit_brain_health(app, BrainHealthEvent { brain_id: ctx.cfg.id.to_string(), state, detail: Some(detail) });
            }
        }
    }

    /// Explicit remember to exactly ONE brain: gates on scope and the confirmed remember slot,
    /// queues the write durably in that brain's own store first, and returns a receipt. Delivery
    /// is a separate step (`deliver`), so a crash after this point leaves a pending row, never a
    /// lost note. Note text is never logged.
    pub fn remember<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        target: &WriteTarget,
        text: &str,
        title: Option<&str>,
    ) -> Result<RememberReceipt, BrainError> {
        let id = target.id();
        let cfg = self.get(id)?;
        if !cfg.enabled {
            return Err(BrainError::Invalid("brain disabled"));
        }
        if !cfg.scopes.contains(&brain_client::config::LocalScope::Write) {
            return Err(BrainError::Scope);
        }
        let profile = self.capabilities(id)?;
        let prepared = outbox::prepare_remember(&cfg, target, &profile, text, title)?;
        let url = store_endpoint(&cfg.endpoint, cfg.allow_private_network)?;
        let store = self.open_store(&cfg)?;
        let queue_id = outbox::enqueue(&store, &prepared, &endpoint_fingerprint(&url))?;
        let _ = emit_brain_queue_changed(app, id.as_str());
        self.ensure_worker(app, id);
        tracing::info!(brain = %id, "remember queued");
        Ok(RememberReceipt { brain_id: id.clone(), brain_name: cfg.name, queue_id, state: QueueState::Pending })
    }

    /// One replay pass over exactly one brain's queue, serialized per brain. Connects first when
    /// needed (offline / auth failures are results, not errors). Never touches another brain.
    pub async fn replay_pass<R: Runtime>(&self, app: &AppHandle<R>, secrets: &SecretsState, id: &BrainId) -> Pass {
        let lock = {
            let mut m = self.send_locks.lock().unwrap_or_else(|p| p.into_inner());
            m.entry(id.clone()).or_default().clone()
        };
        let _guard = lock.lock().await;
        let Ok(cfg) = self.get(id) else { return Pass::Idle };
        if !cfg.enabled {
            return Pass::Idle;
        }
        let Ok(url) = store_endpoint(&cfg.endpoint, cfg.allow_private_network) else { return Pass::Idle };
        let fp = endpoint_fingerprint(&url);
        let Some(store) = self.open_existing_store(id, &cfg.endpoint, cfg.allow_private_network) else { return Pass::Idle };
        let now = outbox::now_ms();
        match outbox::next_wake(&store, now) {
            Ok(Wake::Now) => {}
            Ok(Wake::At(t)) => return Pass::Retry(Duration::from_millis((t - now).max(1) as u64)),
            _ => return Pass::Idle,
        }
        if self.health(id) != Health::Connected {
            match self.connect(app, secrets, id).await {
                Ok(h) if h.state == Health::Connected => {}
                Ok(h) if h.state == Health::AuthRequired => {
                    let _ = outbox::pause_for_auth(&store);
                    let _ = emit_brain_queue_changed(app, id.as_str());
                    return Pass::Blocked;
                }
                Ok(_) => return Pass::Unreachable,
                Err(_) => return Pass::Idle,
            }
        }
        let rt = self.runtimes.lock().unwrap_or_else(|p| p.into_inner()).get(id).cloned();
        let session = match &rt {
            Some(rt) => rt.session.lock().await.clone(),
            None => None,
        };
        let Some(session) = session else { return Pass::Unreachable };
        let rc = self.replay_config();
        let mut rng = outbox::default_rng();
        let report = outbox::run_once(&store, &session, &cfg, &rc, &fp, outbox::now_ms(), &mut rng).await;
        let _ = emit_brain_queue_changed(app, id.as_str());
        let Ok(report) = report else { return Pass::Unreachable };
        let set_health = |state: Health, detail: &'static str| {
            if let Some(rt) = &rt {
                if rt.generation == self.generation(id) {
                    rt.set_health(state);
                    let _ = emit_brain_health(app, BrainHealthEvent { brain_id: id.to_string(), state, detail: Some(detail) });
                }
            }
        };
        if report.blocked_auth {
            set_health(Health::AuthRequired, "authentication_required");
            return Pass::Blocked;
        }
        if report.offline {
            set_health(Health::Offline, "unreachable");
        }
        let now = outbox::now_ms();
        match outbox::next_wake(&store, now) {
            Ok(Wake::Idle) | Err(_) => Pass::Idle,
            Ok(Wake::Now) => Pass::Retry(Duration::from_millis(100)),
            Ok(Wake::At(t)) => Pass::Retry(Duration::from_millis((t - now).max(1) as u64)),
        }
    }

    /// Runs replay passes until this brain has no `pending` or `sending` row, or the timeout
    /// passes. Used by tests and by "send now" style callers.
    pub async fn queue_flush<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        secrets: &SecretsState,
        id: &BrainId,
        timeout: Duration,
    ) -> Result<(), BrainError> {
        self.get(id)?;
        let end = std::time::Instant::now() + timeout;
        loop {
            let pass = self.replay_pass(app, secrets, id).await;
            let busy = self.queue_list(id)?.iter().any(|i| matches!(i.state, QueueState::Pending | QueueState::Sending));
            if !busy || std::time::Instant::now() >= end {
                return Ok(());
            }
            let nap = match pass {
                Pass::Retry(d) => d.clamp(Duration::from_millis(5), Duration::from_millis(50)),
                _ => Duration::from_millis(20),
            };
            tokio::time::sleep(nap).await;
        }
    }

    /// User action on one queued item of one brain: Retry for failed / uncertain items, and the
    /// confirmed release of a held item to the brain's CURRENT endpoint.
    pub fn queue_retry<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        confirmer: &dyn Confirmer,
        id: &BrainId,
        queue_id: i64,
    ) -> Result<(), BrainError> {
        let cfg = self.get(id)?;
        let store = self.open_store(&cfg)?;
        let item = outbox::get(&store, queue_id)?.ok_or(BrainError::Invalid("unknown queue item"))?;
        match item.state {
            QueueState::Held => {
                let msg = format!(
                    "The server address of brain \"{}\" changed after this note was queued. Deliver it to the new address?",
                    cfg.name
                );
                if !confirmer.confirm("Deliver held note?", &msg) {
                    return Err(BrainError::Invalid("delivery not confirmed"));
                }
                let url = store_endpoint(&cfg.endpoint, cfg.allow_private_network)?;
                outbox::release_held(&store, queue_id, &endpoint_fingerprint(&url))?;
            }
            QueueState::Failed | QueueState::Uncertain => outbox::retry(&store, queue_id)?,
            _ => return Err(BrainError::Invalid("queue item cannot be retried")),
        }
        let _ = emit_brain_queue_changed(app, id.as_str());
        self.ensure_worker(app, id);
        Ok(())
    }

    /// Removes one queued item of one brain (never one that is being sent).
    pub fn queue_discard<R: Runtime>(&self, app: &AppHandle<R>, id: &BrainId, queue_id: i64) -> Result<(), BrainError> {
        let cfg = self.get(id)?;
        let store = self.open_store(&cfg)?;
        outbox::discard(&store, queue_id)?;
        let _ = emit_brain_queue_changed(app, id.as_str());
        Ok(())
    }

    /// The queued writes of exactly one brain, newest first.
    pub fn queue_list(&self, id: &BrainId) -> Result<Vec<QueueItem>, BrainError> {
        let cfg = self.get(id)?;
        let store = self.open_store(&cfg)?;
        outbox::list(&store)
    }

    pub async fn disconnect<R: Runtime>(&self, app: &AppHandle<R>, id: &BrainId) -> Result<(), BrainError> {
        self.get(id)?;
        self.drop_runtime(id);
        let _ = emit_brain_health(app, BrainHealthEvent { brain_id: id.to_string(), state: Health::Disconnected, detail: None });
        Ok(())
    }

    /// Connects with a throwaway session, counts tools, closes it. The live runtime is untouched.
    pub async fn test_connection(&self, secrets: &SecretsState, id: &BrainId) -> Result<BrainHealth, BrainError> {
        let cfg = self.get(id)?;
        let res = self.open_session(&cfg, secrets, None).await;
        let res = match res {
            Ok(s) => match s.tool_count().await {
                Ok(_) => Ok(s),
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        };
        let (state, detail) = classify(&res);
        let protocol = res.as_ref().ok().and_then(|s| s.protocol.clone());
        if let Ok(s) = &res {
            s.close();
        }
        Ok(BrainHealth { brain_id: id.clone(), state, detail: detail.map(str::to_string), protocol })
    }

    /// Stores a bearer credential (write-only). The value never appears in any error.
    pub fn set_credential(
        &self,
        kv: &KvStore,
        secrets: &SecretsState,
        id: &BrainId,
        value: &str,
    ) -> Result<(), BrainError> {
        let mut w = self.configs.write().unwrap_or_else(|p| p.into_inner());
        let idx = w.iter().position(|c| &c.id == id).ok_or(BrainError::UnknownBrain)?;
        if w[idx].auth != AuthKind::Bearer {
            return Err(BrainError::Invalid("brain does not use a bearer credential"));
        }
        // A stdio brain has no network origin; its credential goes to the child's env var only.
        let origin = match w[idx].transport {
            Transport::Http => Some(origin_of(&validate_endpoint(&w[idx].endpoint, w[idx].allow_private_network)?)),
            Transport::Stdio => None,
        };
        // Register for redaction BEFORE the value touches the store.
        if !value.trim().is_empty() {
            secrets.registry.register(value.trim());
        }
        store_credential(id, value, secrets.store.as_ref(), &secrets.registry)?;
        let mut next = w.clone();
        next[idx].credential_origin = origin;
        Self::persist(kv, &next)?;
        *w = next;
        // A live transport cannot rotate its bearer: the next connect builds a fresh one.
        self.drop_runtime(id);
        tracing::info!("brain credential stored");
        Ok(())
    }

    pub fn clear_credential(&self, secrets: &SecretsState, id: &BrainId) -> Result<(), BrainError> {
        self.get(id)?;
        self.abort_oauth_flow(id);
        purge_credentials(id, secrets.store.as_ref())?;
        self.drop_runtime(id);
        Ok(())
    }

    // ---- OAuth sign-in (plan 04-25) ----------------------------------------------------------

    /// Drops the brain's running sign-in, if any (closes its loopback listener).
    fn abort_oauth_flow(&self, id: &BrainId) {
        let f = self.oauth_flows.lock().unwrap_or_else(|p| p.into_inner()).remove(id);
        drop(f);
    }

    /// Opens an authorization URL in the system browser through the same scheme validation as
    /// `open_external`; tests swap the launcher through the managed `OpenerState`.
    fn browser_opener<R: Runtime>(app: &AppHandle<R>) -> BrowserOpener {
        let app = app.clone();
        Box::new(move |u| {
            let url = validate_external_url(u.as_str()).map_err(|_| BrainError::Invalid("authorization url"))?;
            let res = match app.try_state::<OpenerState>() {
                Some(o) => o.0.open(url),
                None => SystemOpener.open(url),
            };
            res.map_err(|_| BrainError::Internal)
        })
    }

    /// Starts the OAuth 2.1 sign-in for one brain and returns once the browser was launched. The
    /// rest runs in the background and is reported as `brain:auth {brainId, phase}` events:
    /// started, waiting, then success (after the brain reconnected), failed or cancelled.
    pub async fn oauth_begin<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        secrets: &SecretsState,
        id: &BrainId,
    ) -> Result<(), BrainError> {
        let cfg = self.get(id)?;
        if cfg.auth != AuthKind::OAuth || cfg.transport != Transport::Http {
            return Err(BrainError::Invalid("brain does not use oauth"));
        }
        if !cfg.enabled {
            return Err(BrainError::Invalid("brain disabled"));
        }
        let _ = emit_brain_auth(app, id.as_str(), "started");
        let mut flow = match OAuthFlow::begin(&cfg, secrets.store.clone(), secrets.registry.clone(), Self::browser_opener(app)).await {
            Ok(f) => f,
            Err(e) => {
                // A second begin while one is running must not report the running one as failed.
                if !matches!(e, BrainError::Invalid("sign-in already in progress")) {
                    let _ = emit_brain_auth(app, id.as_str(), "failed");
                }
                return Err(e);
            }
        };
        let Some(rx) = flow.take_result() else { return Err(BrainError::Internal) };
        let serial = self.oauth_seq.fetch_add(1, Ordering::SeqCst);
        let generation = self.generation(id);
        // The brain may have been edited or removed while discovery ran: do not wait for a stale flow.
        if self.get(id).is_err() || self.generation(id) != generation {
            return Err(BrainError::UnknownBrain);
        }
        self.oauth_flows.lock().unwrap_or_else(|p| p.into_inner()).insert(id.clone(), (serial, flow));
        let _ = emit_brain_auth(app, id.as_str(), "waiting");

        let (app, id) = (app.clone(), id.clone());
        tauri::async_runtime::spawn(async move {
            let res = rx.await;
            let Some(brains) = app.try_state::<BrainManager>() else { return };
            {
                let mut m = brains.oauth_flows.lock().unwrap_or_else(|p| p.into_inner());
                if m.iter().any(|(k, (s, _))| *k == id && *s == serial) {
                    m.remove(&id);
                } else if res.is_err() {
                    return; // cancelled or replaced: the canceller reports it
                }
            }
            match res {
                Ok(Ok(())) => {
                    if let Some(secrets) = app.try_state::<SecretsState>() {
                        // The bundle is in the keychain: connect and rediscover with it.
                        brains.reconnect_after_credential_change(&app, &secrets, &id).await;
                    }
                    let _ = emit_brain_auth(&app, id.as_str(), "success");
                }
                Ok(Err(_)) => {
                    let _ = emit_brain_auth(&app, id.as_str(), "failed");
                }
                Err(_) => {}
            }
        });
        Ok(())
    }

    /// Cancels the brain's running sign-in. Nothing running is not an error.
    pub async fn oauth_cancel<R: Runtime>(&self, app: &AppHandle<R>, id: &BrainId) -> Result<(), BrainError> {
        self.get(id)?;
        let f = self.oauth_flows.lock().unwrap_or_else(|p| p.into_inner()).remove(id);
        if let Some((_, flow)) = f {
            flow.cancel().await;
            let _ = emit_brain_auth(app, id.as_str(), "cancelled");
        }
        Ok(())
    }

    /// Signs out: removes the OAuth bundle and any bearer value, then reconnects so the brain
    /// reports `authRequired` (a brain with no bundle is refused without any network use).
    pub async fn oauth_sign_out<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        secrets: &SecretsState,
        id: &BrainId,
    ) -> Result<(), BrainError> {
        self.clear_credential(secrets, id)?;
        self.reconnect_after_credential_change(app, secrets, id).await;
        Ok(())
    }

    /// Applies a patch. An endpoint ORIGIN change purges the credential(s), re-stamps
    /// `credential_origin`, bumps the generation and holds queued writes, so a stored
    /// credential can never be sent to a host the owner did not give it to.
    pub fn update(
        &self,
        kv: &KvStore,
        secrets: &SecretsState,
        id: &BrainId,
        patch: BrainPatch,
    ) -> Result<BrainSummary, BrainError> {
        let mut w = self.configs.write().unwrap_or_else(|p| p.into_inner());
        let idx = w.iter().position(|c| &c.id == id).ok_or(BrainError::UnknownBrain)?;
        let old = w[idx].clone();
        let mut cfg = old.clone();

        if let Some(n) = patch.name {
            cfg.name = n;
        }
        if let Some(s) = patch.scopes {
            cfg.scopes = s;
        }
        if let Some(s) = patch.oauth_scopes {
            cfg.oauth_scopes = s;
        }
        if let Some(e) = patch.enabled {
            cfg.enabled = e;
        }
        if let Some(m) = patch.slot_overrides {
            // The remember slot is only ever set through `brain_slot_set` (explicit confirmation, D-06).
            if by_slot(&m, Slot::Remember) != by_slot(&cfg.slot_overrides, Slot::Remember) {
                return Err(BrainError::Invalid("remember slot is set with brain_slot_set"));
            }
            cfg.slot_overrides = m;
        }
        if let Some(l) = patch.lifecycle {
            cfg.lifecycle = Some(l);
        }
        if let Some(p) = patch.allow_private_network {
            cfg.allow_private_network = p;
        }
        if let Some(a) = patch.auth {
            cfg.auth = a;
        }
        if let Some(e) = patch.endpoint {
            // A stdio brain's endpoint is only a display label of its (immutable) command.
            if old.transport == Transport::Stdio {
                return Err(BrainError::Invalid("a local program cannot be edited; remove and re-add the brain"));
            }
            cfg.endpoint = e;
        }
        cfg.validate_basic()?;
        if cfg.transport == Transport::Stdio {
            check_stdio_auth(&cfg)?;
        }
        let lname = cfg.name.to_lowercase();
        if w.iter().any(|c| c.id != cfg.id && c.name.to_lowercase() == lname) {
            return Err(BrainError::Invalid("duplicate name"));
        }

        let mut origin_changed = false;
        if cfg.transport == Transport::Http {
            // Re-validates the existing endpoint too (covers allow_private true -> false).
            let new_url = validate_endpoint(&cfg.endpoint, cfg.allow_private_network)?;
            let new_origin = origin_of(&new_url);
            let old_origin = validate_endpoint(&old.endpoint, true).ok().map(|u| origin_of(&u));
            origin_changed = old_origin.as_deref() != Some(new_origin.as_str());
            if origin_changed {
                cfg.credential_origin = Some(new_origin);
            }
        }
        // A different auth kind invalidates whatever was stored for the old kind.
        let auth_changed = cfg.auth != old.auth;

        if origin_changed || auth_changed || cfg.endpoint != old.endpoint {
            // A sign-in still waiting for the browser must not store tokens after this edit.
            self.abort_oauth_flow(id);
        }
        // NEGATIVE CONTROL (neg_keep_credential): the credential survives an origin change.
        if (origin_changed || auth_changed) && cfg!(not(feature = "neg_keep_credential")) {
            purge_credentials(id, secrets.store.as_ref())?;
        }
        if origin_changed {
            self.bump_generation(id);
        }
        let conn_changed = origin_changed
            || auth_changed
            || cfg.endpoint != old.endpoint
            || cfg.allow_private_network != old.allow_private_network
            || cfg.lifecycle != old.lifecycle
            || cfg.enabled != old.enabled;
        if conn_changed {
            self.drop_runtime(id);
        }
        if cfg.transport == Transport::Http {
            let new_url = validate_endpoint(&cfg.endpoint, cfg.allow_private_network)?;
            let fp = endpoint_fingerprint(&new_url);
            if let Some(store) = self.open_existing_store(id, &old.endpoint, true) {
                if origin_changed && cfg!(not(feature = "neg_keep_credential")) {
                    store.outbox_hold_mismatched(&fp).map_err(|_| BrainError::Internal)?;
                }
                store.set_endpoint_fp(&fp).map_err(|_| BrainError::Internal)?;
            }
        }

        let mut next = w.clone();
        next[idx] = cfg.clone();
        Self::persist(kv, &next)?;
        *w = next;
        tracing::info!(origin_changed, "brain updated");
        Ok(BrainSummary::from_config(&cfg, credential_exists(&cfg.id, secrets.store.as_ref()), self.health(id)))
    }

    /// Removes a brain: credentials, per-brain directory and config entry. Other brains untouched.
    /// With queued (non-sent) writes the caller must pass `confirm_discard_queue` AND the
    /// confirmer must agree.
    pub fn remove(
        &self,
        kv: &KvStore,
        secrets: &SecretsState,
        confirmer: &dyn Confirmer,
        id: &BrainId,
        confirm_discard_queue: bool,
    ) -> Result<(), BrainError> {
        let mut w = self.configs.write().unwrap_or_else(|p| p.into_inner());
        let idx = w.iter().position(|c| &c.id == id).ok_or(BrainError::UnknownBrain)?;
        let cfg = w[idx].clone();

        let queued: i64 = self
            .open_existing_store(id, &cfg.endpoint, true)
            .and_then(|s| {
                s.with_conn(|c| c.query_row("SELECT COUNT(*) FROM outbox WHERE state <> 'sent'", [], |r| r.get(0)))
                    .ok()
            })
            .unwrap_or(0);
        if queued > 0 {
            if !confirm_discard_queue {
                return Err(BrainError::Invalid("queued writes need confirmation"));
            }
            let msg = format!("Remove brain \"{}\" and discard {} queued write(s)? This cannot be undone.", cfg.name, queued);
            if !confirmer.confirm("Remove brain", &msg) {
                return Err(BrainError::Invalid("removal not confirmed"));
            }
        }

        self.abort_oauth_flow(id);
        purge_credentials(id, secrets.store.as_ref())?;
        BrainStore::delete_dir(&self.data_dir, id).map_err(|_| BrainError::Internal)?;
        let mut next = w.clone();
        next.remove(idx);
        Self::persist(kv, &next)?;
        *w = next;
        self.bump_generation(id);
        self.stop_worker(id);
        self.drop_runtime(id);
        tracing::info!("brain removed");
        Ok(())
    }

    /// NEGATIVE CONTROL (neg_write_fanout): ids of every configured brain.
    #[cfg(feature = "neg_write_fanout")]
    pub fn neg_all_ids(&self) -> Vec<BrainId> {
        self.configs.read().unwrap_or_else(|p| p.into_inner()).iter().map(|c| c.id.clone()).collect()
    }

    pub fn list(&self, secrets: &dyn SecretStore) -> Vec<BrainSummary> {
        self.configs
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|c| BrainSummary::from_config(c, credential_exists(&c.id, secrets), self.health(&c.id)))
            .collect()
    }

    fn add_stdio(
        &self,
        kv: &KvStore,
        secrets: &dyn SecretStore,
        confirmer: &dyn Confirmer,
        input: NewBrain,
    ) -> Result<BrainSummary, BrainError> {
        let spec = input.stdio.clone().ok_or(BrainError::Invalid("stdio config missing"))?;
        spec.validate()?;
        let label = std::path::Path::new(&spec.command)
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
            .or_else(|| spec.command.rsplit(['/', '\\']).next().map(str::to_string))
            .filter(|n| !n.is_empty())
            .ok_or(BrainError::Invalid("invalid command"))?;
        let cfg = BrainConfig {
            id: BrainId::generate(),
            name: input.name,
            endpoint: format!("stdio:{label}"),
            transport: Transport::Stdio,
            auth: input.auth,
            scopes: input.scopes,
            oauth_scopes: Vec::new(),
            enabled: true,
            preset_id: None,
            slot_overrides: Default::default(),
            lifecycle: None,
            allow_private_network: false,
            credential_origin: None,
            stdio: Some(spec.clone()),
        };
        cfg.validate_basic()?;
        check_stdio_auth(&cfg)?;
        {
            let w = self.configs.read().unwrap_or_else(|p| p.into_inner());
            if w.len() >= MAX_BRAINS {
                return Err(BrainError::Invalid("too many brains"));
            }
            let lname = cfg.name.to_lowercase();
            if w.iter().any(|c| c.name.to_lowercase() == lname) {
                return Err(BrainError::Invalid("duplicate name"));
            }
        }
        // Native confirmation BEFORE anything is persisted. Shows the full command line and the
        // credential variable NAME; never a credential value (none exists yet at this point).
        if !confirmer.confirm("Run local program?", &stdio_confirm_message(&cfg.name, &spec)) {
            return Err(BrainError::Invalid("local program not confirmed"));
        }
        let mut w = self.configs.write().unwrap_or_else(|p| p.into_inner());
        if w.len() >= MAX_BRAINS {
            return Err(BrainError::Invalid("too many brains"));
        }
        let lname = cfg.name.to_lowercase();
        if w.iter().any(|c| c.name.to_lowercase() == lname) {
            return Err(BrainError::Invalid("duplicate name"));
        }
        let mut next = w.clone();
        next.push(cfg.clone());
        Self::persist(kv, &next)?;
        *w = next;
        tracing::info!(count = w.len(), "stdio brain added");
        Ok(BrainSummary::from_config(&cfg, credential_exists(&cfg.id, secrets), Health::Disconnected))
    }

    fn persist(kv: &KvStore, brains: &[BrainConfig]) -> Result<(), BrainError> {
        let json = serde_json::to_string(&serde_json::json!({ "version": SCHEMA_VERSION, "brains": brains }))
            .map_err(|_| BrainError::Internal)?;
        kv.set_internal(BRAINS_KEY, &json).map_err(|_| BrainError::Internal)
    }

    /// Adds an http brain; a stdio brain is refused here because it needs the native confirmation
    /// (see `add_confirmed`).
    pub fn add(&self, kv: &KvStore, secrets: &dyn SecretStore, input: NewBrain) -> Result<BrainSummary, BrainError> {
        self.add_confirmed(kv, secrets, &AutoConfirmer(false), input)
    }

    /// Adds a brain. A stdio brain runs a local program, so the owner must approve the exact
    /// command line in a native dialog BEFORE anything is stored (D-12, T-04-24-1).
    pub fn add_confirmed(
        &self,
        kv: &KvStore,
        secrets: &dyn SecretStore,
        confirmer: &dyn Confirmer,
        input: NewBrain,
    ) -> Result<BrainSummary, BrainError> {
        if input.transport == Transport::Stdio {
            return self.add_stdio(kv, secrets, confirmer, input);
        }
        let preset = match input.preset_id.as_deref() {
            Some(pid) => Some(preset::find(pid).ok_or(BrainError::Invalid("unknown preset"))?),
            None => None,
        };
        let url = validate_endpoint(&input.endpoint, input.allow_private_network)?;
        let cfg = BrainConfig {
            id: BrainId::generate(),
            name: input.name,
            endpoint: input.endpoint,
            transport: input.transport,
            auth: input.auth,
            scopes: input.scopes,
            oauth_scopes: input.oauth_scopes,
            enabled: true,
            preset_id: input.preset_id,
            slot_overrides: preset.map(|p| p.slot_map).unwrap_or_default(),
            lifecycle: None,
            allow_private_network: input.allow_private_network,
            credential_origin: Some(origin_of(&url)),
            stdio: input.stdio,
        };
        cfg.validate_basic()?;

        let mut w = self.configs.write().unwrap_or_else(|p| p.into_inner());
        if w.len() >= MAX_BRAINS {
            return Err(BrainError::Invalid("too many brains"));
        }
        let lname = cfg.name.to_lowercase();
        if w.iter().any(|c| c.name.to_lowercase() == lname) {
            return Err(BrainError::Invalid("duplicate name"));
        }
        let mut next = w.clone();
        next.push(cfg.clone());
        Self::persist(kv, &next)?;
        *w = next;
        tracing::info!(count = w.len(), "brain added");
        Ok(BrainSummary::from_config(&cfg, credential_exists(&cfg.id, secrets), Health::Disconnected))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain_client::config::{AuthKind, LocalScope};
    use secrets::MemoryStore;
    use std::sync::Arc;

    fn cfg_of(m: &BrainManager, id: &BrainId) -> Result<BrainConfig, BrainError> {
        m.get(id)
    }

    fn new_brain(name: &str, endpoint: &str) -> NewBrain {
        NewBrain {
            name: name.into(),
            endpoint: endpoint.into(),
            transport: Transport::Http,
            auth: AuthKind::Bearer,
            scopes: vec![LocalScope::Read],
            oauth_scopes: vec![],
            preset_id: None,
            allow_private_network: false,
            stdio: None,
        }
    }

    fn setup() -> (tempfile::TempDir, KvStore, MemoryStore, BrainManager) {
        let d = tempfile::tempdir().unwrap();
        let kv = KvStore::open(d.path()).unwrap();
        let m = BrainManager::load(&kv, d.path());
        (d, kv, MemoryStore::new(), m)
    }

    #[test]
    fn persists_across_reload() {
        let (d, kv, s, m) = setup();
        let sum = m.add(&kv, &s, new_brain("A", "https://a.example.com/mcp")).unwrap();
        let kv2 = KvStore::open(d.path()).unwrap();
        let m2 = BrainManager::load(&kv2, d.path());
        let l = m2.list(&s);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].id, sum.id);
        assert_eq!(cfg_of(&m2, &sum.id).unwrap().credential_origin.as_deref(), Some("https://a.example.com:443"));
    }

    #[test]
    fn corrupt_value_loads_empty() {
        let d = tempfile::tempdir().unwrap();
        let kv = KvStore::open(d.path()).unwrap();
        kv.set_internal(BRAINS_KEY, "{not json").unwrap();
        assert!(BrainManager::load(&kv, d.path()).list(&MemoryStore::new()).is_empty());
    }

    #[test]
    fn newer_version_loads_empty_and_keeps_stored_value() {
        let d = tempfile::tempdir().unwrap();
        let kv = KvStore::open(d.path()).unwrap();
        let raw = r#"{"version":2,"brains":[]}"#;
        kv.set_internal(BRAINS_KEY, raw).unwrap();
        let m = BrainManager::load(&kv, d.path());
        assert!(m.list(&MemoryStore::new()).is_empty());
        assert_eq!(kv.get_internal(BRAINS_KEY).as_deref(), Some(raw));
    }

    #[test]
    fn ssrf_blocked_endpoint_refused() {
        let (_d, kv, s, m) = setup();
        for ep in ["http://169.254.169.254/mcp", "http://10.0.0.5/mcp", "https://10.0.0.5/mcp"] {
            let e = m.add(&kv, &s, new_brain("x", ep)).unwrap_err();
            assert!(matches!(e, BrainError::EndpointBlocked(_)), "{ep}");
        }
        assert!(m.list(&s).is_empty());
        assert!(kv.get_internal(BRAINS_KEY).is_none());
    }

    #[test]
    fn duplicate_name_refused() {
        let (_d, kv, s, m) = setup();
        m.add(&kv, &s, new_brain("Work", "https://a.example.com/mcp")).unwrap();
        let e = m.add(&kv, &s, new_brain("work", "https://b.example.com/mcp")).unwrap_err();
        assert_eq!(e, BrainError::Invalid("duplicate name"));
    }

    #[test]
    fn thirty_third_brain_refused() {
        let (_d, kv, s, m) = setup();
        for i in 0..MAX_BRAINS {
            m.add(&kv, &s, new_brain(&format!("b{i}"), "https://a.example.com/mcp")).unwrap();
        }
        let e = m.add(&kv, &s, new_brain("overflow", "https://a.example.com/mcp")).unwrap_err();
        assert_eq!(e, BrainError::Invalid("too many brains"));
    }

    #[test]
    fn preset_id_applies_slot_overrides_and_unknown_refused() {
        let (_d, kv, s, m) = setup();
        let nb = preset::find("gbrain").unwrap().to_new_brain(None);
        let sum = m.add(&kv, &s, nb).unwrap();
        assert_eq!(sum.slot_overrides.len(), 4);
        assert_eq!(sum.endpoint, "http://127.0.0.1:8080/mcp");
        let mut bad = new_brain("z", "https://a.example.com/mcp");
        bad.preset_id = Some("nope".into());
        assert!(m.add(&kv, &s, bad).is_err());
    }

    #[test]
    fn ids_unique_and_valid() {
        let (_d, kv, s, m) = setup();
        let a = m.add(&kv, &s, new_brain("a", "https://a.example.com/mcp")).unwrap();
        let b = m.add(&kv, &s, new_brain("b", "https://a.example.com/mcp")).unwrap();
        assert_ne!(a.id, b.id);
        assert!(BrainId::parse(a.id.as_str()).is_ok());
    }

    #[test]
    fn stdio_add_refused_without_confirmation_and_unknown_get() {
        let (_d, kv, s, m) = setup();
        let mut nb = new_brain("s", "x");
        nb.transport = Transport::Stdio;
        assert!(matches!(m.add(&kv, &s, nb), Err(BrainError::Invalid(_))));
        assert_eq!(cfg_of(&m, &BrainId::parse("nope").unwrap()).unwrap_err(), BrainError::UnknownBrain);
    }

    // ---- plan 04-11: credential / update / remove ----

    fn secrets_state() -> (Arc<MemoryStore>, SecretsState) {
        let mem = Arc::new(MemoryStore::new());
        (mem.clone(), SecretsState::new(mem, redact::Registry::new()))
    }

    fn bearer_exists(mem: &MemoryStore, id: &BrainId) -> bool {
        credential_exists(id, mem)
    }

    fn seed_outbox(m: &BrainManager, id: &BrainId, endpoint: &str, n: usize) {
        let url = validate_endpoint(endpoint, true).unwrap();
        let fp = endpoint_fingerprint(&url);
        let store = BrainStore::open(m.data_dir(), id, &fp).unwrap();
        store
            .with_conn(|c| {
                for i in 0..n {
                    c.execute(
                        "INSERT INTO outbox(client_request_id, tool, args_json, endpoint_fp, state, created_at) VALUES(?1,'remember','{}',?2,'pending',0)",
                        [format!("req-{i}"), fp.clone()],
                    )?;
                }
                Ok(())
            })
            .unwrap();
    }

    fn states(m: &BrainManager, id: &BrainId) -> Vec<String> {
        let store = BrainStore::open(m.data_dir(), id, "ignored").unwrap();
        store
            .with_conn(|c| {
                let mut st = c.prepare("SELECT state FROM outbox ORDER BY id")?;
                let rows = st.query_map([], |r| r.get::<_, String>(0))?;
                rows.collect()
            })
            .unwrap()
    }

    fn path_patch(endpoint: &str) -> BrainPatch {
        BrainPatch { endpoint: Some(endpoint.into()), ..Default::default() }
    }

    #[test]
    fn origin_change_purges_credential() {
        let (_d, kv, _s, m) = setup();
        let (mem, ss) = secrets_state();
        let a = m.add(&kv, mem.as_ref(), new_brain("a", "https://a.example.com/mcp")).unwrap();
        m.set_credential(&kv, &ss, &a.id, "tok-aaaaaaaa").unwrap();
        assert!(bearer_exists(&mem, &a.id));
        assert_eq!(cfg_of(&m, &a.id).unwrap().credential_origin.as_deref(), Some("https://a.example.com:443"));
        let g0 = m.generation(&a.id);
        let out = m.update(&kv, &ss, &a.id, path_patch("https://c.example.com/mcp")).unwrap();
        assert!(!bearer_exists(&mem, &a.id));
        assert!(!out.has_credential);
        assert_eq!(cfg_of(&m, &a.id).unwrap().credential_origin.as_deref(), Some("https://c.example.com:443"));
        assert!(m.generation(&a.id) > g0);
    }

    #[test]
    fn path_only_change_keeps_credential() {
        let (_d, kv, _s, m) = setup();
        let (mem, ss) = secrets_state();
        let a = m.add(&kv, mem.as_ref(), new_brain("a", "https://a.example.com/mcp")).unwrap();
        m.set_credential(&kv, &ss, &a.id, "tok-aaaaaaaa").unwrap();
        let out = m.update(&kv, &ss, &a.id, path_patch("https://A.example.com:443/v2/mcp")).unwrap();
        assert!(bearer_exists(&mem, &a.id));
        assert!(out.has_credential);
        assert_eq!(out.endpoint, "https://A.example.com:443/v2/mcp");
        assert_eq!(cfg_of(&m, &a.id).unwrap().credential_origin.as_deref(), Some("https://a.example.com:443"));
    }

    #[test]
    fn origin_change_holds_queue() {
        let (_d, kv, _s, m) = setup();
        let (mem, ss) = secrets_state();
        let a = m.add(&kv, mem.as_ref(), new_brain("a", "https://a.example.com/mcp")).unwrap();
        seed_outbox(&m, &a.id, "https://a.example.com/mcp", 2);
        // path-only change must not hold anything
        m.update(&kv, &ss, &a.id, path_patch("https://a.example.com/other")).unwrap();
        assert_eq!(states(&m, &a.id), ["pending", "pending"]);
        m.update(&kv, &ss, &a.id, path_patch("https://c.example.com/mcp")).unwrap();
        assert_eq!(states(&m, &a.id), ["held", "held"]);
    }

    #[test]
    fn update_validates_endpoint_and_private_flag() {
        let (_d, kv, _s, m) = setup();
        let (mem, ss) = secrets_state();
        let a = m.add(&kv, mem.as_ref(), new_brain("a", "https://a.example.com/mcp")).unwrap();
        let e = m.update(&kv, &ss, &a.id, path_patch("http://10.0.0.5/mcp")).unwrap_err();
        assert!(matches!(e, BrainError::EndpointBlocked(_)));
        // loopback needs the flag; true -> false re-validates the existing endpoint
        let mut nb = new_brain("lo", "http://127.0.0.1:9/mcp");
        nb.allow_private_network = true;
        let lo = m.add(&kv, mem.as_ref(), nb).unwrap();
        let off = BrainPatch { allow_private_network: Some(false), ..Default::default() };
        assert!(m.update(&kv, &ss, &lo.id, off).is_err());
        assert!(cfg_of(&m, &lo.id).unwrap().allow_private_network);
        // duplicate name refused, other fields apply
        m.add(&kv, mem.as_ref(), new_brain("b", "https://b.example.com/mcp")).unwrap();
        let dup = BrainPatch { name: Some("B".into()), ..Default::default() };
        assert_eq!(m.update(&kv, &ss, &a.id, dup).unwrap_err(), BrainError::Invalid("duplicate name"));
        let ok = BrainPatch { name: Some("renamed".into()), enabled: Some(false), ..Default::default() };
        let out = m.update(&kv, &ss, &a.id, ok).unwrap();
        assert_eq!((out.name.as_str(), out.enabled), ("renamed", false));
    }

    #[test]
    fn remove_deletes_everything_for_that_brain_only() {
        let (d, kv, _s, m) = setup();
        let (mem, ss) = secrets_state();
        let a = m.add(&kv, mem.as_ref(), new_brain("a", "https://a.example.com/mcp")).unwrap();
        let b = m.add(&kv, mem.as_ref(), new_brain("b", "https://b.example.com/mcp")).unwrap();
        for x in [&a, &b] {
            m.set_credential(&kv, &ss, &x.id, "tok-xxxxxxxx").unwrap();
            BrainStore::open(d.path(), &x.id, "fp").unwrap();
        }
        m.remove(&kv, &ss, &AutoConfirmer(false), &a.id, false).unwrap();
        assert!(!bearer_exists(&mem, &a.id));
        assert!(!d.path().join("brains").join(a.id.as_str()).exists());
        assert!(cfg_of(&m, &a.id).is_err());
        assert!(bearer_exists(&mem, &b.id));
        assert!(d.path().join("brains").join(b.id.as_str()).exists());
        assert_eq!(m.list(mem.as_ref()).len(), 1);
        // persisted
        let kv2 = KvStore::open(d.path()).unwrap();
        assert_eq!(BrainManager::load(&kv2, d.path()).list(mem.as_ref()).len(), 1);
        assert_eq!(m.remove(&kv, &ss, &AutoConfirmer(true), &a.id, true).unwrap_err(), BrainError::UnknownBrain);
    }

    #[test]
    fn remove_with_queue_needs_confirmation() {
        let (d, kv, _s, m) = setup();
        let (mem, ss) = secrets_state();
        let a = m.add(&kv, mem.as_ref(), new_brain("a", "https://a.example.com/mcp")).unwrap();
        m.set_credential(&kv, &ss, &a.id, "tok-aaaaaaaa").unwrap();
        seed_outbox(&m, &a.id, "https://a.example.com/mcp", 1);
        // flag false -> refused
        assert!(matches!(m.remove(&kv, &ss, &AutoConfirmer(true), &a.id, false), Err(BrainError::Invalid(_))));
        // flag true but dialog says no -> refused, nothing changed
        assert!(matches!(m.remove(&kv, &ss, &AutoConfirmer(false), &a.id, true), Err(BrainError::Invalid(_))));
        assert!(bearer_exists(&mem, &a.id));
        assert!(d.path().join("brains").join(a.id.as_str()).exists());
        assert!(cfg_of(&m, &a.id).is_ok());
        // confirmed -> removed
        m.remove(&kv, &ss, &AutoConfirmer(true), &a.id, true).unwrap();
        assert!(cfg_of(&m, &a.id).is_err());
    }

    #[test]
    fn set_credential_rules() {
        let (_d, kv, _s, m) = setup();
        let (mem, ss) = secrets_state();
        let mut nb = new_brain("open", "https://a.example.com/mcp");
        nb.auth = AuthKind::None;
        let none = m.add(&kv, mem.as_ref(), nb).unwrap();
        assert!(matches!(m.set_credential(&kv, &ss, &none.id, "tok-aaaaaaaa"), Err(BrainError::Invalid(_))));
        let a = m.add(&kv, mem.as_ref(), new_brain("a", "https://a.example.com/mcp")).unwrap();
        for bad in ["", "   ", "has\nnewline-value", &"x".repeat(8193)] {
            assert!(matches!(m.set_credential(&kv, &ss, &a.id, bad), Err(BrainError::Invalid(_))), "{bad:?}");
        }
        assert_eq!(m.set_credential(&kv, &ss, &BrainId::parse("nope").unwrap(), "tok-aaaaaaaa"), Err(BrainError::UnknownBrain));
        assert!(!bearer_exists(&mem, &a.id));
        m.set_credential(&kv, &ss, &a.id, "  tok-aaaaaaaa \n").unwrap();
        assert!(bearer_exists(&mem, &a.id));
        m.clear_credential(&ss, &a.id).unwrap();
        assert!(!bearer_exists(&mem, &a.id));
        assert!(cfg_of(&m, &a.id).is_ok(), "config stays after clear");
        assert!(!redact::scrub("x tok-aaaaaaaa y", &ss.registry).contains("tok-aaaaaaaa"));
    }

    #[test]
    fn credential_never_in_errors() {
        let (d, kv, _s, m) = setup();
        let (mem, ss) = secrets_state();
        let canary = "CANARY-credential-value-123";
        let mut nb = new_brain("open", "https://a.example.com/mcp");
        nb.auth = AuthKind::None;
        let none = m.add(&kv, mem.as_ref(), nb).unwrap();
        let a = m.add(&kv, mem.as_ref(), new_brain("a", "https://a.example.com/mcp")).unwrap();
        let errs = [
            m.set_credential(&kv, &ss, &none.id, canary).unwrap_err(),
            m.set_credential(&kv, &ss, &BrainId::parse("nope").unwrap(), canary).unwrap_err(),
            m.set_credential(&kv, &ss, &a.id, &format!("{canary}\n{}", "x".repeat(9000))).unwrap_err(),
            m.set_credential(&kv, &ss, &a.id, &format!("{canary}\u{0}")).unwrap_err(),
        ];
        for e in errs {
            assert!(!e.to_string().contains(canary), "{e}");
            assert!(!format!("{e:?}").contains(canary), "{e:?}");
            assert!(!serde_json::to_string(&e).unwrap().contains(canary));
        }
        // a broken store must not leak either
        drop(d);
    }
}
