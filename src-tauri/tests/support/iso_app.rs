//! IsoApp: the ONLY surface the isolation tests call (plan 04-04).
//!
//! The API was fixed in 04-04 and every body is now implemented (the last, stdio, in 04-24).
//! Wraps a Tauri mock-runtime app, a MemoryStore secret backend and a temp app-data dir, driven
//! against `RecordingServer`s.
#![allow(unused_variables)]

use super::recording_server::RecordingServer;
use brain_client::netpolicy::{endpoint_fingerprint, validate_endpoint};
use brain_client::outbox::ReplayConfig;
use brain_client::store::BrainStore;
use brain_client::types::BrainSearchEvent;
use brain_client::BrainId;
use lattice_lib::brain_state::{AutoConfirmer, BrainConfirmer, BrainManager};
use lattice_lib::commands::brain as bc;
use lattice_lib::kv::KvStore;
use lattice_lib::state::SecretsState;
use secrets::{MemoryStore, SecretKey, SecretStore};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{ipc::CallbackFn, ipc::InvokeBody, Listener, Manager, WebviewWindowBuilder};
use lattice_lib::commands::external::{Opener, OpenerState};
use lattice_lib::error::AppError;

type Wv = tauri::WebviewWindow<tauri::test::MockRuntime>;

/// Keeps the (non-Sync) mock App alive for the lifetime of the harness. It is never touched
/// after construction, so sharing the wrapper across threads is sound.
struct KeepAlive(#[allow(dead_code)] tauri::App<tauri::test::MockRuntime>);
unsafe impl Send for KeepAlive {}
unsafe impl Sync for KeepAlive {}

// ---- log capture (04-12) --------------------------------------------------------------------
//
// One process-wide subscriber (production filter, from `lattice_lib::logging`) writes every line
// through a scrubber into a shared in-memory buffer. The scrubber applies the registries of the
// IsoApps that are alive RIGHT NOW (union), so a restarted app only benefits from tokens that its
// own, initially EMPTY, registry learned through `connect`. Registries are keyed per app and
// removed when the app (or its pre-restart incarnation) goes away. Tests use random per-World
// tokens, so another test's registry can never mask this test's leak.

struct LogHub {
    buf: Mutex<Vec<u8>>,
    registries: Mutex<HashMap<u64, redact::Registry>>,
}

fn hub() -> &'static LogHub {
    static HUB: OnceLock<LogHub> = OnceLock::new();
    HUB.get_or_init(|| LogHub { buf: Mutex::new(Vec::new()), registries: Mutex::new(HashMap::new()) })
}

struct HubWriter {
    line: Vec<u8>,
}

impl HubWriter {
    fn emit(&mut self, bytes: &[u8]) {
        let mut text = String::from_utf8_lossy(bytes).into_owned();
        let regs: Vec<redact::Registry> = hub().registries.lock().unwrap().values().cloned().collect();
        for r in &regs {
            text = redact::scrub(&text, r);
        }
        if regs.is_empty() {
            text = redact::scrub(&text, &redact::Registry::new());
        }
        hub().buf.lock().unwrap().extend_from_slice(text.as_bytes());
    }
}

impl Write for HubWriter {
    fn write(&mut self, d: &[u8]) -> std::io::Result<usize> {
        self.line.extend_from_slice(d);
        while let Some(pos) = self.line.iter().position(|b| *b == b'\n') {
            let l: Vec<u8> = self.line.drain(..=pos).collect();
            self.emit(&l);
        }
        Ok(d.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        if !self.line.is_empty() {
            let l = std::mem::take(&mut self.line);
            self.emit(&l);
        }
        Ok(())
    }
}

impl Drop for HubWriter {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

#[derive(Clone)]
struct HubMake;

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for HubMake {
    type Writer = HubWriter;
    fn make_writer(&'a self) -> HubWriter {
        HubWriter { line: Vec::new() }
    }
}

fn init_logging() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = tracing::subscriber::set_global_default(lattice_lib::logging::subscriber(HubMake));
    });
}

/// Registers an app's registry with the hub for as long as the guard lives.
struct LogGuard(u64);

impl LogGuard {
    fn register(reg: redact::Registry) -> LogGuard {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::SeqCst);
        hub().registries.lock().unwrap().insert(id, reg);
        LogGuard(id)
    }
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        hub().registries.lock().unwrap().remove(&self.0);
    }
}

// ---- fake system browser (04-25) -------------------------------------------------------------

/// One plain HTTP/1.1 GET over a raw socket (no HTTP client dependency in the test crate).
/// Returns the status code, lowercase header pairs and the body.
async fn http_get(url: &str) -> Option<(u16, Vec<(String, String)>, String)> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let rest = url.strip_prefix("http://")?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let mut sock = tokio::net::TcpStream::connect(authority).await.ok()?;
    let req = format!("GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
    sock.write_all(req.as_bytes()).await.ok()?;
    let mut raw = Vec::new();
    sock.read_to_end(&mut raw).await.ok()?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n")?;
    let mut lines = head.lines();
    let status: u16 = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    Some((status, headers, body.to_string()))
}

/// Stands in for the user's browser: opens the authorization URL and follows the redirect chain
/// (the mock authorization server answers 302 to the loopback callback).
struct FakeBrowser;

impl Opener for FakeBrowser {
    fn open(&self, url: &str) -> Result<(), AppError> {
        let mut cur = url.to_string();
        tauri::async_runtime::spawn(async move {
            for _ in 0..5 {
                let Some((status, headers, _)) = http_get(&cur).await else { return };
                match headers.iter().find(|(k, _)| k == "location") {
                    Some((_, loc)) if (300..400).contains(&status) => cur = loc.clone(),
                    _ => return,
                }
            }
        });
        Ok(())
    }
}

/// Harness options that survive `restart`.
#[derive(Clone, Copy)]
pub struct IsoOpts {
    /// Retry schedule of the replay workers (milliseconds, so tests stay fast).
    pub replay: ReplayConfig,
    /// What the native confirmation dialog answers.
    pub confirm: bool,
}

impl Default for IsoOpts {
    fn default() -> Self {
        Self {
            replay: ReplayConfig { base_backoff_ms: 20, max_backoff_ms: 200, max_attempts: 8, jitter_pct: 0 },
            confirm: true,
        }
    }
}

pub struct IsoApp {
    opts: IsoOpts,
    _app: KeepAlive,
    wv: Wv,
    mem: Arc<MemoryStore>,
    dir: tempfile::TempDir,
    /// UI-only selection. Nothing in Rust reads it (no command takes or consults it).
    ui_active: Mutex<Option<String>>,
    /// Brains whose remember slot the harness has already mapped (the add_brain helper adds
    /// brains without a preset, so the explicit, confirmed mapping is done once per brain).
    remember_ready: tokio::sync::Mutex<std::collections::HashSet<String>>,
    /// `brain:auth` payloads the webview would have received, in order. (04-25)
    auth_events: Arc<Mutex<Vec<Value>>>,
    _log: LogGuard,
}

impl IsoApp {
    /// Mock-runtime app + MemoryStore + temp app-data dir over the given servers. (04-11)
    pub async fn new(servers: &[&RecordingServer]) -> IsoApp {
        Self::new_with(servers, IsoOpts::default()).await
    }

    /// Like `new`, with an explicit retry schedule and confirmation answer. (04-22)
    pub async fn new_with(servers: &[&RecordingServer], opts: IsoOpts) -> IsoApp {
        Self::assemble(tempfile::tempdir().unwrap(), Arc::new(MemoryStore::new()), opts)
    }

    /// Builds an app over `dir` and `mem` with a NEW, EMPTY redact registry (a fresh process).
    fn assemble(dir: tempfile::TempDir, mem: Arc<MemoryStore>, opts: IsoOpts) -> IsoApp {
        init_logging();
        let registry = redact::Registry::new();
        let log = LogGuard::register(registry.clone());
        let kv = KvStore::open(dir.path()).unwrap();
        let brains = BrainManager::load(&kv, dir.path());
        brains.set_replay_config(opts.replay);
        let app = mock_builder()
            .manage(SecretsState::new(mem.clone(), registry))
            .manage(brains)
            .manage(kv)
            .manage(BrainConfirmer(Arc::new(AutoConfirmer(opts.confirm))))
            .manage(OpenerState(Arc::new(FakeBrowser)))
            .invoke_handler(tauri::generate_handler![
                bc::brain_preset_list,
                bc::brain_list,
                bc::brain_add,
                bc::brain_update,
                bc::brain_remove,
                bc::brain_set_credential,
                bc::brain_clear_credential,
                bc::brain_connect,
                bc::brain_disconnect,
                bc::brain_test_connection,
                bc::brain_capabilities,
                bc::brain_slot_set,
                bc::brain_search,
                bc::brain_search_cancel,
                bc::brain_recall,
                bc::brain_pages_list,
                bc::brain_page_get,
                bc::brain_skills_list,
                bc::brain_skill_get,
                bc::brain_remember,
                bc::brain_queue_list,
                bc::brain_queue_retry,
                bc::brain_queue_discard,
                bc::brain_oauth_begin,
                bc::brain_oauth_cancel,
                bc::brain_read,
                bc::brain_public_info,
            ])
            .build(mock_context(noop_assets()))
            .unwrap();
        let wv = WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
        let auth_events: Arc<Mutex<Vec<Value>>> = Default::default();
        let sink = auth_events.clone();
        wv.listen("brain:auth", move |e| {
            if let Ok(v) = serde_json::from_str::<Value>(e.payload()) {
                sink.lock().unwrap().push(v);
            }
        });
        // App start: brains with queued work resume replay on their own.
        app.state::<BrainManager>().start_workers(app.handle());
        IsoApp {
            opts,
            _app: KeepAlive(app),
            wv,
            mem,
            dir,
            ui_active: Mutex::new(None),
            remember_ready: Default::default(),
            auth_events,
            _log: log,
        }
    }

    /// Adds a brain; returns its id. (04-11)
    pub async fn add_brain(&self, name: &str, url: &str, scopes: &[&str], allow_private: bool) -> String {
        let v = self
            .invoke_raw(
                "brain_add",
                json!({"input": {
                    "name": name, "endpoint": url, "transport": "http", "auth": "bearer",
                    "scopes": scopes, "oauthScopes": [], "presetId": null,
                    "allowPrivateNetwork": allow_private, "stdio": null
                }}),
            )
            .await
            .expect("brain_add");
        v["id"].as_str().unwrap().to_string()
    }

    /// Write-only credential set into the keychain entry `brain:<id>`. (04-11)
    pub async fn set_credential(&self, id: &str, value: &str) {
        self.invoke_raw("brain_set_credential", json!({"brainId": id, "value": value}))
            .await
            .expect("brain_set_credential");
    }

    /// Edits the endpoint; an origin change must purge the credential and hold queued items. (04-11)
    pub async fn update_endpoint(&self, id: &str, url: &str) {
        self.invoke_raw("brain_update", json!({"brainId": id, "patch": {"endpoint": url}}))
            .await
            .expect("brain_update");
    }

    /// Test seeding: writes `n` pending outbox rows (bound to the brain's CURRENT endpoint) straight
    /// into its store, standing in for `remember` while down (queue wiring arrives in 04-22).
    pub fn seed_outbox(&self, id: &str, url: &str, n: usize) {
        let fp = endpoint_fingerprint(&validate_endpoint(url, true).unwrap());
        let store = BrainStore::open(self.dir.path(), &BrainId::parse(id).unwrap(), &fp).unwrap();
        store
            .with_conn(|c| {
                for i in 0..n {
                    c.execute(
                        "INSERT INTO outbox(client_request_id, tool, args_json, endpoint_fp, state, created_at) VALUES(?1,'remember','{}',?2,'pending',0)",
                        [format!("seed-{id}-{i}"), fp.clone()],
                    )?;
                }
                Ok(())
            })
            .unwrap();
    }

    /// Test inspection: outbox row states read straight from the brain's store file.
    pub fn outbox_states(&self, id: &str) -> Vec<String> {
        let store = BrainStore::open(self.dir.path(), &BrainId::parse(id).unwrap(), "unused").unwrap();
        store
            .with_conn(|c| {
                let mut st = c.prepare("SELECT state FROM outbox ORDER BY id")?;
                let rows = st.query_map([], |r| r.get::<_, String>(0))?;
                rows.collect()
            })
            .unwrap()
    }

    /// Connect + discover; resolves to the BrainHealth object. (04-12)
    pub async fn connect(&self, id: &str) -> Result<Value, String> {
        self.invoke_raw("brain_connect", json!({"brainId": id})).await
    }

    /// Capability profile for a brain. (04-13)
    pub async fn capabilities(&self, id: &str) -> Result<Value, String> {
        self.invoke_raw("brain_capabilities", json!({"brainId": id})).await
    }

    /// Sets (`Some`) or clears (`None`) a slot override; returns the new profile. (04-13)
    pub async fn slot_set(&self, id: &str, slot: &str, tool: Option<&str>, confirmed: bool) -> Result<Value, String> {
        self.invoke_raw("brain_slot_set", json!({"brainId": id, "slot": slot, "tool": tool, "confirmed": confirmed}))
            .await
    }

    /// Search over the given brains (one fan-out call); returns the collected channel events. (04-17)
    pub async fn search(&self, ids: &[&str], query: &str) -> Vec<Value> {
        self.read_events(true, ids, query).await
    }

    /// Recall over the given brains (same shape as `search`). (04-17)
    pub async fn recall(&self, ids: &[&str], query: &str) -> Vec<Value> {
        self.read_events(false, ids, query).await
    }

    /// One search / recall command call over all `ids` and waits for the stream's `done` event.
    /// A call refused before streaming starts is reported as `{"kind":"refused","error":"[brain/...] ..."}`.
    pub async fn read_events(&self, search: bool, ids: &[&str], query: &str) -> Vec<Value> {
        self.read_call(search, ids.iter().map(|s| s.to_string()).collect(), query).await
    }

    /// ONE command call with exactly the given id list (so the Rust validation sees it as sent).
    pub async fn read_call(&self, search: bool, ids: Vec<String>, query: &str) -> Vec<Value> {
        self.read_call_cancel(search, ids, query, None).await
    }

    /// Like `read_call`; with `cancel_after` the test calls `brain_search_cancel` for the stream
    /// after that delay.
    pub async fn read_call_cancel(
        &self,
        search: bool,
        ids: Vec<String>,
        query: &str,
        cancel_after: Option<std::time::Duration>,
    ) -> Vec<Value> {
        let app = self._app.0.handle().clone();
        let events: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(vec![]));
        let sink = events.clone();
        let channel = tauri::ipc::Channel::<BrainSearchEvent>::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(j) = body {
                sink.lock().unwrap().push(serde_json::from_str(&j).unwrap());
            }
            Ok(())
        });
        let brains = app.state::<BrainManager>();
        let started = if search {
            bc::brain_search(ids, query.to_string(), 20, channel, app.clone(), brains).await
        } else {
            bc::brain_recall(ids, query.to_string(), 20, channel, app.clone(), brains).await
        };
        let search_id = match started {
            Ok(id) => id,
            Err(e) => return vec![json!({"kind": "refused", "error": serde_json::to_value(&e).unwrap()})],
        };
        if let Some(d) = cancel_after {
            tokio::time::sleep(d).await;
            bc::brain_search_cancel(search_id, app.state::<BrainManager>()).await.expect("cancel");
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            if events.lock().unwrap().iter().any(|e| e["kind"] == "done") {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "read stream never finished");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        // Cancelling a finished stream stays a no-op.
        bc::brain_search_cancel(search_id, app.state::<BrainManager>()).await.expect("late cancel");
        let out = events.lock().unwrap().drain(..).collect();
        out
    }

    /// Path of a brain's own cache database (`<app-data>/brains/<id>/brain.db`). (04-17)
    pub fn db_path(&self, id: &str) -> PathBuf {
        self.dir.path().join("brains").join(id).join("brain.db")
    }

    /// Test-side open of brain `db_of`'s cache database as brain `as_brain` (what a shared or
    /// mis-routed cache would do). Fails with `WrongBrain` when the file belongs to another brain. (04-17)
    pub fn open_cache_as(&self, db_of: &str, as_brain: &str) -> Result<BrainStore, brain_client::store::StoreError> {
        // The store resolves `<app-data>/brains/<id>/brain.db`, so copy the file under the other
        // brain's name inside a scratch app-data dir and open it there as `as_brain`.
        let scratch = tempfile::tempdir().expect("scratch dir");
        let dest = scratch.path().join("brains").join(as_brain);
        std::fs::create_dir_all(&dest).expect("scratch brain dir");
        std::fs::copy(self.db_path(db_of), dest.join("brain.db")).expect("copy db");
        BrainStore::open(scratch.path(), &BrainId::parse(as_brain).unwrap(), "unused")
    }

    /// Cache rows (key, value as text) persisted in a brain's own database. Reopens that brain's
    /// own file, so it shows exactly what the brain stored. (04-17)
    pub fn cache_rows(&self, id: &str) -> Vec<(String, String)> {
        assert!(self.db_path(id).exists(), "no database for brain {id}");
        let store = BrainStore::open(self.dir.path(), &BrainId::parse(id).unwrap(), "unused").unwrap();
        store
            .with_conn(|c| {
                let mut st = c.prepare("SELECT key, value FROM cache ORDER BY key")?;
                let rows = st.query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, String::from_utf8_lossy(&r.get::<_, Vec<u8>>(1)?).into_owned()))
                })?;
                rows.collect()
            })
            .unwrap()
    }

    /// The brain id recorded in a brain database's `meta` table. (04-17)
    pub fn db_meta_brain_id(&self, id: &str) -> String {
        let store = BrainStore::open(self.dir.path(), &BrainId::parse(id).unwrap(), "unused").unwrap();
        store.with_conn(|c| c.query_row("SELECT brain_id FROM meta", [], |r| r.get::<_, String>(0))).unwrap()
    }

    /// Single-brain page fetch. (04-18)
    pub async fn page_get(&self, id: &str, page: &str) -> Result<Value, String> {
        self.invoke_raw("brain_page_get", json!({"brainId": id, "pageId": page})).await
    }

    /// One page of a brain's page list. (04-18)
    pub async fn pages_list(&self, id: &str, cursor: Option<&str>) -> Result<Value, String> {
        self.invoke_raw("brain_pages_list", json!({"brainId": id, "cursor": cursor})).await
    }

    /// A brain's skills (read-only). (04-18)
    pub async fn skills_list(&self, id: &str) -> Result<Value, String> {
        self.invoke_raw("brain_skills_list", json!({"brainId": id})).await
    }

    /// One skill with its text body (display only). (04-18)
    pub async fn skill_get(&self, id: &str, skill: &str) -> Result<Value, String> {
        self.invoke_raw("brain_skill_get", json!({"brainId": id, "skillId": skill})).await
    }

    /// Write to exactly one brain. Takes a single string id so fan-out inputs ("*", "a,b", "") reach Rust validation.
    /// Waits until the queued write has settled (delivered or given up) before returning the receipt. (04-21)
    pub async fn remember(&self, id: &str, text: &str) -> Result<Value, String> {
        self.map_remember_slot(id).await;
        let receipt = self.remember_nowait(id, text).await?;
        let (brain, queue_id) = (receipt["brainId"].as_str().unwrap_or(id).to_string(), receipt["queueId"].as_i64().unwrap());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let items = self.queue_list(&brain).await;
            let state = items.iter().find(|i| i["id"] == queue_id).and_then(|i| i["state"].as_str().map(str::to_string));
            if !matches!(state.as_deref(), Some("pending") | Some("sending")) {
                return Ok(receipt);
            }
            assert!(std::time::Instant::now() < deadline, "queued write never settled");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    /// The raw command call: returns as soon as the write is queued. (04-21)
    pub async fn remember_nowait(&self, id: &str, text: &str) -> Result<Value, String> {
        self.invoke_raw("brain_remember", json!({"brainId": id, "text": text, "title": null})).await
    }

    /// Explicitly maps and confirms the remember slot of a KNOWN brain, once (what the slot
    /// editor does for a brain added without a preset). Needs no network when the brain's
    /// capabilities are already known; connects otherwise. Unknown ids are left alone.
    async fn map_remember_slot(&self, id: &str) {
        let mut ready = self.remember_ready.lock().await;
        if ready.contains(id) {
            return;
        }
        let known = self
            .invoke_raw("brain_list", json!({}))
            .await
            .map(|v| v.as_array().is_some_and(|a| a.iter().any(|b| b["id"] == id)))
            .unwrap_or(false);
        if !known {
            return;
        }
        if self.slot_set(id, "remember", Some("remember"), true).await.is_err() {
            let _ = self.connect(id).await;
            let _ = self.slot_set(id, "remember", Some("remember"), true).await;
        }
        ready.insert(id.to_string());
    }

    /// Queues a write and returns as soon as it is durable: does not wait for delivery, so it
    /// also works while the brain is down. Maps the remember slot first (as `remember` does). (04-22)
    pub async fn remember_queued(&self, id: &str, text: &str) -> Result<Value, String> {
        self.map_remember_slot(id).await;
        self.remember_nowait(id, text).await
    }

    /// Outbox items for a brain, newest first. (04-21)
    pub async fn queue_list(&self, id: &str) -> Vec<Value> {
        let v = self.invoke_raw("brain_queue_list", json!({"brainId": id})).await.expect("brain_queue_list");
        v.as_array().cloned().unwrap_or_default()
    }

    /// Replays the outbox for a brain. (04-22)
    /// Runs replay passes for that brain until nothing is pending (or 30 s pass), then returns its queue.
    pub async fn queue_flush(&self, id: &str) -> Result<Value, String> {
        let app = self._app.0.handle().clone();
        let brain = BrainId::parse(id).map_err(|e| e.to_string())?;
        let brains = app.state::<BrainManager>();
        let secrets = app.state::<SecretsState>();
        brains
            .queue_flush(&app, &secrets, &brain, std::time::Duration::from_secs(30))
            .await
            .map_err(|e| e.to_string())?;
        Ok(Value::Array(self.queue_list(id).await))
    }

    /// UI-only active brain. Must not influence any Rust routing. (04-11)
    pub async fn set_ui_active(&self, id: &str) {
        *self.ui_active.lock().unwrap() = Some(id.to_string());
    }

    /// Removes a brain: keychain, directory, runtime, outbox. (04-11)
    pub async fn remove_brain(&self, id: &str) -> Result<Value, String> {
        self.invoke_raw("brain_remove", json!({"brainId": id, "confirmDiscardQueue": true})).await
    }

    /// Models a fresh process: same app-data dir and MemoryStore contents, NEW empty redact Registry. (04-12)
    pub async fn restart(self) -> IsoApp {
        let IsoApp { opts, _app, wv, mem, dir, ui_active: _, remember_ready: _, auth_events: _, _log } = self;
        // The old process' background workers die with it.
        _app.0.state::<BrainManager>().shutdown_workers();
        drop(wv);
        drop(_app);
        drop(_log); // the old process' registry is gone
        Self::assemble(dir, mem, opts)
    }

    /// Everything logged so far in this process, after scrubbing with the live registries. (04-12)
    pub async fn log_text(&self) -> String {
        String::from_utf8_lossy(&hub().buf.lock().unwrap()).into_owned()
    }

    /// Raw command invoke for the serialization sweep. (04-11)
    pub async fn invoke_raw(&self, cmd: &str, args: Value) -> Result<Value, String> {
        get_ipc_response(
            &self.wv,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: InvokeBody::Json(args),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|b| b.deserialize::<Value>().unwrap())
        .map_err(|e| match e {
            Value::String(s) => s,
            other => other.to_string(),
        })
    }

    /// Every registered `brain_*` command name. (04-11)
    pub fn all_brain_commands(&self) -> Vec<String> {
        let list = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/commands.list")).unwrap();
        list.lines().map(str::trim).filter(|l| l.starts_with("brain_")).map(str::to_string).collect()
    }

    /// Test hook: crash with an item left in `sending`. (04-22)
    /// The brain's worker is aborted and its newest outbox row is rewritten to `sending`, which is
    /// what a process death during a send leaves behind. Call `restart` next.
    pub async fn kill_mid_sending(&self, id: &str) {
        let brain = BrainId::parse(id).unwrap();
        self._app.0.state::<BrainManager>().stop_worker(&brain);
        let store = BrainStore::open(self.dir.path(), &brain, "unused").unwrap();
        let n = store
            .with_conn(|c| c.execute("UPDATE outbox SET state='sending' WHERE id=(SELECT MAX(id) FROM outbox)", []))
            .unwrap();
        assert_eq!(n, 1, "no outbox row to leave in sending");
    }

    /// Outbox row used by tests that need the raw column (`idempotent`, `attempts`). (04-22)
    pub fn outbox_rows(&self, id: &str) -> Vec<(i64, String, i64, i64)> {
        let store = BrainStore::open(self.dir.path(), &BrainId::parse(id).unwrap(), "unused").unwrap();
        store
            .with_conn(|c| {
                let mut st = c.prepare("SELECT id, state, idempotent, attempts FROM outbox ORDER BY id")?;
                let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
                rows.collect()
            })
            .unwrap()
    }

    /// Rewrites the queue row's endpoint fingerprint, as if the brain had been queued against a
    /// different server. (04-22)
    pub fn age_queue_row_fp(&self, id: &str, queue_id: i64, fp: &str) {
        let store = BrainStore::open(self.dir.path(), &BrainId::parse(id).unwrap(), "unused").unwrap();
        store.with_conn(|c| c.execute("UPDATE outbox SET endpoint_fp=?1 WHERE id=?2", (fp, queue_id))).unwrap();
    }

    // ---- OAuth (04-25) -----------------------------------------------------------------------

    /// Adds an OAuth brain (no credential is ever typed in); returns its id.
    pub async fn add_oauth_brain(&self, name: &str, url: &str, allow_private: bool) -> String {
        let v = self
            .invoke_raw(
                "brain_add",
                json!({"input": {
                    "name": name, "endpoint": url, "transport": "http", "auth": "oauth",
                    "scopes": ["read", "write"], "oauthScopes": [], "presetId": null,
                    "allowPrivateNetwork": allow_private, "stdio": null
                }}),
            )
            .await
            .expect("brain_add oauth");
        v["id"].as_str().unwrap().to_string()
    }

    /// Starts the sign-in command (returns once the browser was launched).
    pub async fn oauth_begin(&self, id: &str) -> Result<Value, String> {
        self.invoke_raw("brain_oauth_begin", json!({"brainId": id})).await
    }

    pub async fn oauth_cancel(&self, id: &str) -> Result<Value, String> {
        self.invoke_raw("brain_oauth_cancel", json!({"brainId": id})).await
    }

    /// Phase words emitted on `brain:auth` for one brain, in order.
    pub fn auth_phases(&self, id: &str) -> Vec<String> {
        self.auth_events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e["brainId"] == id)
            .filter_map(|e| e["phase"].as_str().map(str::to_string))
            .collect()
    }

    /// Raw `brain:auth` payloads (to check they carry only a brain id and a phase).
    pub fn auth_payloads(&self) -> Vec<Value> {
        self.auth_events.lock().unwrap().clone()
    }

    /// Drives the whole sign-in against the mock authorization server through the fake browser:
    /// begin, then wait for the final phase. Panics unless it ends in `success`.
    pub async fn oauth_sign_in(&self, id: &str) {
        self.oauth_begin(id).await.expect("brain_oauth_begin");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let phases = self.auth_phases(id);
            if let Some(last) = phases.last().filter(|p| matches!(p.as_str(), "success" | "failed" | "cancelled")) {
                assert_eq!(last, "success", "sign-in ended with {phases:?}");
                return;
            }
            assert!(std::time::Instant::now() < deadline, "sign-in never finished: {phases:?}");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    /// Sign out (clears the OAuth bundle); the command reconnects and reports the new state.
    pub async fn oauth_sign_out(&self, id: &str) -> Result<Value, String> {
        self.invoke_raw("brain_clear_credential", json!({"brainId": id})).await
    }

    /// Live health state word of a brain, as `brain_list` reports it.
    pub async fn health_of(&self, id: &str) -> String {
        let v = self.invoke_raw("brain_list", json!({})).await.expect("brain_list");
        v.as_array()
            .and_then(|a| a.iter().find(|b| b["id"] == id))
            .and_then(|b| b["health"].as_str().map(str::to_string))
            .unwrap_or_default()
    }

    /// Test seeding: puts a raw value straight into the keychain stand-in (`kind` e.g. "brain-oauth").
    pub fn seed_secret(&self, kind: &str, id: &str, value: &str) {
        self.mem.set(&SecretKey::new(kind, id).unwrap(), secrets::SecretString::from(value.to_string())).unwrap();
    }

    /// Whether a keychain entry exists (`kind` is e.g. "brain"). (04-11)
    pub fn keychain_exists(&self, kind: &str, id: &str) -> bool {
        self.mem.exists(&SecretKey::new(kind, id).unwrap()).unwrap()
    }

    /// App-data directory. (04-11)
    pub fn data_dir(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    /// Adds a stdio brain (the native confirmation answers per `IsoOpts.confirm`); returns its id. (04-24)
    pub async fn add_stdio_brain(&self, name: &str, command: &str, args: &[&str], credential_env: &str) -> String {
        let v = self
            .invoke_raw(
                "brain_add",
                json!({"input": {
                    "name": name, "endpoint": "", "transport": "stdio", "auth": "bearer",
                    "scopes": ["read"], "oauthScopes": [], "presetId": null,
                    "allowPrivateNetwork": false,
                    "stdio": {"command": command, "args": args, "credentialEnv": credential_env}
                }}),
            )
            .await
            .expect("brain_add stdio");
        v["id"].as_str().unwrap().to_string()
    }

    /// Path of the Node binary, if installed.
    pub fn node_path() -> Option<String> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path).map(|d| d.join("node")).find(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned())
    }

    /// Absolute path of the stdio MCP fixture script.
    pub fn stdio_fixture() -> String {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../fixtures/brain/stdio-server.mjs")
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    /// Connects the stdio brain through the app's normal connect path and returns the environment
    /// its fixture child reported through a normal `search` (the fixture puts its env in the row). (04-24)
    pub async fn stdio_child_env(&self, id: &str) -> Vec<(String, String)> {
        let h = self.connect(id).await.expect("connect stdio brain");
        assert_eq!(h["state"], "connected", "stdio brain not connected: {h}");
        let ev = self.search(&[id], "env").await;
        let snippet = ev
            .iter()
            .filter(|e| e["kind"] == "batch")
            .flat_map(|e| e["items"].as_array().cloned().unwrap_or_default())
            .find_map(|r| r["snippet"].as_str().map(str::to_string))
            .unwrap_or_else(|| panic!("no env row: {ev:?}"));
        let m: std::collections::BTreeMap<String, String> = serde_json::from_str(&snippet).expect("env json");
        m.into_iter().collect()
    }
}
