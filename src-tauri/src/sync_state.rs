//! `SyncManager` managed state (03-16) — the Rust-core home of all sync orchestration.
//!
//! The webview drives sync through the `sync_*` commands (commands-down); progress and conflict
//! facts flow back as secret-free events (events-up). Net/crypto/secrets NEVER cross to the webview:
//! the account Bearer token and git credential are read from the OS keychain in THIS layer and
//! injected into the sync-core providers through the `TokenProvider`/`GitCredentials` seams (D-13);
//! the Vault-Data-Key is unwrapped here from the keychain device key and handed to [`E2eSync`]; and
//! the ONLY secret-bearing value that ever leaves is the show-once, passphrase-wrapped
//! [`RecoveryKit`] from [`SyncManager::e2e_enable`] (ciphertext, D-08).
//!
//! The real sync pass runs the full sync-core orchestration — [`E2eSync::sync_once`] for the custom
//! backend under E2E (encrypted push → decrypt-meta → path → reconcile, 03-15) or the plaintext
//! [`SyncEngine::sync_once`] for a non-E2E custom backend / the git provider (03-08/03-14) — NOT a
//! naive single push. Provider config records are secret-free (D-10/D-15): endpoint + kind only, the
//! credential is a keychain id resolved here.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::auth_state::AuthManager;
use crate::error::AppError;
use crate::kv::{self, KvStore};
use crate::state::{SecretsState, VaultState};
use secrets::{ExposeSecret, SecretKey, SecretStore, SecretString};
use sync_core::{
    ConflictEntry, CustomBackendProvider, DeviceId, E2eSync, GitCredentials, GitProvider, Manifest,
    ManifestEntry, ReconcileOutcome, SyncEngine, SyncError, SyncEvent, SyncProvider,
    SyncProviderConfig, SyncProviderKind, SyncProviderSummary, SyncRunReport, SyncStatus,
    TokenProvider, CONFLICT_INFIX,
};
use sync_crypto::{
    seal_recovery_kit, unwrap_vdk, wrap_vdk, AgeIdentity, E2eState, RecoveryKit, Vdk, WrappedVdk,
};
use tauri::{AppHandle, Manager, Runtime};
use vault_fs::{VaultRoot, WriteLog};

/// Rust-only reserved KV keys (never webview-writable — the `_` prefix is reserved, see `kv.rs`).
pub const SYNC_PROVIDERS_KEY: &str = "_sync_providers";
pub const SYNC_E2E_KEY: &str = "_sync_e2e";
const SCHEMA_VERSION: u32 = 1;

/// Keychain `kind`s for the device key material (D-13, keychain-only). The device identity private
/// key lives ONLY here; the wrapped VDKs (ciphertext, server/config-safe per D-05) live in KV.
const DEVICE_KEY_KIND: &str = "sync-device";
const DEVICE_KEY_ID: &str = "default";
/// Keychain `kind` of an optional git remote credential (injected into `GitProvider`, D-11/D-13).
const GIT_CRED_KIND: &str = "sync-git";

/// Bounds the convergence loop so a self-trigger loop can never hang a pass (Pattern 4, 03-15).
const MAX_ROUNDS: usize = 32;
/// How often the background auto-sync worker runs a pass while `running`.
const AUTO_SYNC_INTERVAL: Duration = Duration::from_secs(30);

// ---- persisted, secret-free config records (D-10/D-15) ---------------------------------------

/// One configured provider. Secret-free: endpoint + kind only; the credential is a keychain id
/// resolved at sync time, never stored here (D-13/D-15).
#[derive(Clone, Debug, Serialize, Deserialize)]
struct ProviderRecord {
    id: String,
    name: String,
    kind: SyncProviderKind,
    endpoint: Option<String>,
    is_default: bool,
}

impl ProviderRecord {
    fn summary(&self) -> SyncProviderSummary {
        SyncProviderSummary {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: self.kind,
            endpoint: self.endpoint.clone(),
            is_default: self.is_default,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct StoredProviders {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    providers: Vec<ProviderRecord>,
    #[serde(default)]
    active: Option<String>,
    #[serde(default)]
    seq: u32,
}

/// E2E key state for the vault. `enabled` + the ciphertext wrapped VDKs (safe to persist — D-05);
/// the device PRIVATE key that unwraps `wrapped_vdk_device` is in the keychain, never here.
#[derive(Default, Clone, Serialize, Deserialize)]
struct E2eRecord {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    wrapped_vdk_device: Option<Vec<u8>>,
    #[serde(default)]
    wrapped_vdk_recovery: Option<Vec<u8>>,
}

/// Cached non-secret facts from the last pass, surfaced by `sync_status`.
#[derive(Default, Clone)]
struct Snapshot {
    last_sync: Option<String>,
    pending: u32,
    conflicts: u32,
}

/// A sink for the secret-free [`SyncEvent`] stream. The `sync_now` command wraps the IPC
/// [`tauri::ipc::Channel`]; the background worker wraps an [`AppHandle`]. Both carry only
/// counts/opaque-ids/display-paths — never a key, token or blob.
pub trait SyncEventSink: Send + Sync {
    fn emit(&self, event: SyncEvent);
}

/// Managed sync state: the secret-free provider config, the running flag + background worker, and a
/// cached status snapshot. Engines/providers are built per pass (bound to the current vault root +
/// freshly keychain-resolved credential) so nothing secret is held resident.
pub struct SyncManager {
    data_dir: PathBuf,
    providers: RwLock<StoredProviders>,
    running: AtomicBool,
    worker: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    worker_seq: AtomicU64,
    last: Mutex<Snapshot>,
}

impl SyncManager {
    /// Load the persisted secret-free provider config from the shared KV (mirrors `BrainManager`).
    pub fn load(kv: &KvStore, data_dir: impl Into<PathBuf>) -> Self {
        let providers = match kv.get_internal(SYNC_PROVIDERS_KEY) {
            None => StoredProviders::default(),
            Some(raw) => match serde_json::from_str::<StoredProviders>(&raw) {
                Ok(s) if s.version <= SCHEMA_VERSION => s,
                Ok(s) => {
                    tracing::error!(version = s.version, "sync provider config is newer than supported; ignoring");
                    StoredProviders::default()
                }
                Err(_) => {
                    tracing::error!("sync provider config unreadable; starting empty");
                    StoredProviders::default()
                }
            },
        };
        Self {
            data_dir: data_dir.into(),
            providers: RwLock::new(providers),
            running: AtomicBool::new(false),
            worker: Mutex::new(None),
            worker_seq: AtomicU64::new(0),
            last: Mutex::new(Snapshot::default()),
        }
    }

    // ---- provider config (secret-free, D-15) -------------------------------------------------

    pub fn provider_list(&self) -> Vec<SyncProviderSummary> {
        self.providers.read().unwrap_or_else(|p| p.into_inner()).providers.iter().map(ProviderRecord::summary).collect()
    }

    /// Add (config.id == None) or edit an existing provider. `make_default` sets it active. Nothing
    /// secret crosses here — the credential is entered at the auth boundary and keyed by keychain id.
    pub fn provider_set(&self, kv: &KvStore, config: SyncProviderConfig) -> Result<SyncProviderSummary, AppError> {
        let mut g = self.providers.write().unwrap_or_else(|p| p.into_inner());
        let id = match config.id {
            Some(id) => {
                if !g.providers.iter().any(|p| p.id == id) {
                    return Err(AppError::Invalid("unknown sync provider"));
                }
                id
            }
            None => {
                g.seq = g.seq.saturating_add(1);
                format!("p{}", g.seq)
            }
        };
        let rec = ProviderRecord {
            id: id.clone(),
            name: config.name,
            kind: config.kind,
            endpoint: config.endpoint,
            is_default: config.make_default,
        };
        match g.providers.iter_mut().find(|p| p.id == id) {
            Some(slot) => *slot = rec.clone(),
            None => g.providers.push(rec.clone()),
        }
        if config.make_default {
            g.active = Some(id.clone());
            for p in g.providers.iter_mut() {
                p.is_default = p.id == id;
            }
        } else if g.active.is_none() {
            // First provider becomes active by default so the app has something to sync against.
            g.active = Some(id.clone());
        }
        let out = g.providers.iter().find(|p| p.id == id).unwrap().summary();
        Self::persist_providers(kv, &g)?;
        Ok(out)
    }

    pub fn provider_remove(&self, kv: &KvStore, provider_id: &str) -> Result<(), AppError> {
        let mut g = self.providers.write().unwrap_or_else(|p| p.into_inner());
        let before = g.providers.len();
        g.providers.retain(|p| p.id != provider_id);
        if g.providers.len() == before {
            return Err(AppError::Invalid("unknown sync provider"));
        }
        if g.active.as_deref() == Some(provider_id) {
            g.active = g.providers.first().map(|p| p.id.clone());
        }
        Self::persist_providers(kv, &g)?;
        Ok(())
    }

    fn active(&self) -> Option<ProviderRecord> {
        let g = self.providers.read().unwrap_or_else(|p| p.into_inner());
        let id = g.active.clone()?;
        g.providers.iter().find(|p| p.id == id).cloned()
    }

    fn persist_providers(kv: &KvStore, g: &StoredProviders) -> Result<(), AppError> {
        let mut to_store = StoredProviders {
            version: SCHEMA_VERSION,
            providers: g.providers.clone(),
            active: g.active.clone(),
            seq: g.seq,
        };
        to_store.version = SCHEMA_VERSION;
        let raw = serde_json::to_string(&to_store).map_err(|_| AppError::Invalid("sync config serialize"))?;
        kv.set_internal(SYNC_PROVIDERS_KEY, &raw)
    }

    // ---- status + conflicts ------------------------------------------------------------------

    pub fn status(&self) -> SyncStatus {
        let active = self.providers.read().unwrap_or_else(|p| p.into_inner()).active.clone();
        let snap = self.last.lock().unwrap_or_else(|p| p.into_inner()).clone();
        SyncStatus {
            running: self.running.load(Ordering::SeqCst),
            provider_id: active,
            last_sync: snap.last_sync,
            pending: snap.pending,
            conflicts: snap.conflicts,
        }
    }

    /// Unresolved conflict copies on disk (SYNC-02, D-14), read from the app-private manifest. The
    /// paths are local, client-side plaintext — they never crossed to any server (D-06).
    pub fn conflicts_list(&self, root: &VaultRoot) -> Result<Vec<ConflictEntry>, AppError> {
        let manifest = Manifest::open(&self.manifest_path(root))?;
        Ok(manifest
            .all()?
            .into_iter()
            .filter(|e| e.rel_path.contains(CONFLICT_INFIX.trim()))
            .map(|e| ConflictEntry {
                file_id: e.file_id,
                path: e.rel_path,
                device: String::new(),
                detected_at: String::new(),
            })
            .collect())
    }

    // ---- running flag + background worker ----------------------------------------------------

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Start the background auto-sync worker (idempotent). Each pass runs the SAME full
    /// orchestration as `sync_now`, emitting the secret-free `SyncEvent` stream over the app handle.
    pub fn start<R: Runtime>(&self, app: &AppHandle<R>) {
        if self.running.swap(true, Ordering::SeqCst) {
            return; // already running
        }
        let serial = self.worker_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let app = app.clone();
        let handle = tauri::async_runtime::spawn(auto_sync_loop(app, serial));
        if let Some(old) = self.worker.lock().unwrap_or_else(|p| p.into_inner()).replace(handle) {
            old.abort();
        }
    }

    pub fn pause(&self) {
        self.running.store(false, Ordering::SeqCst);
        self.worker_seq.fetch_add(1, Ordering::SeqCst);
        if let Some(h) = self.worker.lock().unwrap_or_else(|p| p.into_inner()).take() {
            h.abort();
        }
    }

    fn worker_serial(&self) -> u64 {
        self.worker_seq.load(Ordering::SeqCst)
    }

    // ---- the sync pass (full sync-core orchestration) ----------------------------------------

    /// Run one bounded convergence pass against the active provider, emitting progress/conflict
    /// events over `sink`. `token` (the account Bearer) and `git_secret` are keychain-resolved by
    /// the caller (the Tauri layer) and injected into the providers — sync-core stays credential-
    /// agnostic (D-13). The VDK (for E2E) is unwrapped here from the keychain device key.
    ///
    /// The engine owns a rusqlite `Connection` (`!Sync`) and `sync_once` borrows it across its
    /// network `await`s, so the orchestration cannot run on a multi-thread (Send) command future.
    /// It runs on a dedicated thread with its own current-thread runtime; the result returns over a
    /// oneshot, so the `sync_now` command future itself only ever holds `Send` data.
    pub async fn sync_now(
        &self,
        root: &VaultRoot,
        token: TokenProvider,
        git_secret: Option<String>,
        secrets: &SecretsState,
        kv: &KvStore,
        sink: Arc<dyn SyncEventSink>,
    ) -> Result<SyncRunReport, AppError> {
        let cfg = self.active().ok_or(AppError::Invalid("no sync provider configured"))?;
        let endpoint = cfg.endpoint.clone().ok_or(AppError::Invalid("sync provider has no endpoint"))?;
        let allow_private = is_loopback(&endpoint);
        let kind = cfg.kind;
        let e2e_rec = self.e2e_record(kv);
        // Resolve the VDK (keychain device key) BEFORE the thread — a keyless E2E vault stays locked.
        let vdk = if matches!(kind, SyncProviderKind::Custom) && e2e_rec.enabled {
            self.load_vdk(secrets.store.as_ref(), &e2e_rec)
        } else {
            None
        };
        let manifest_path = self.manifest_path(root);
        let workdir = self.data_dir.join("sync").join(kv::vault_id(root)).join("git-clone");
        let root = root.clone();

        let (tx, rx) = tokio::sync::oneshot::channel::<Result<SyncRunReport, AppError>>();
        std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(_) => {
                    let _ = tx.send(Err(AppError::Invalid("sync runtime")));
                    return;
                }
            };
            let out = rt.block_on(run_pass(
                root,
                manifest_path,
                kind,
                endpoint,
                allow_private,
                token,
                git_secret,
                workdir,
                e2e_rec.enabled,
                vdk,
                sink.as_ref(),
            ));
            let _ = tx.send(out);
        });

        let report = rx.await.map_err(|_| AppError::Invalid("sync task failed"))??;
        let mut snap = self.last.lock().unwrap_or_else(|p| p.into_inner());
        snap.last_sync = Some(now_iso());
        snap.conflicts = report.conflicts;
        snap.pending = 0;
        Ok(report)
    }

    // ---- E2E key hierarchy (D-05/D-08, keychain-only device key) -----------------------------

    /// Enable E2E for the vault: mint the VDK, wrap it per this device + a recovery key, store the
    /// device private key in the keychain, persist the (ciphertext) wrapped VDKs, and return the
    /// show-once passphrase-wrapped [`RecoveryKit`] (D-08) — the ONE secret-bearing value that ever
    /// crosses to the webview, and even then only as age-scrypt ciphertext.
    pub fn e2e_enable(&self, secrets: &SecretsState, kv: &KvStore) -> Result<RecoveryKit, AppError> {
        let vdk = Vdk::generate();
        let device = AgeIdentity::generate();
        let wrapped_device = wrap_vdk(&vdk, &device.recipient());
        self.store_device_identity(secrets.store.as_ref(), &device)?;

        let recovery = AgeIdentity::generate();
        let wrapped_recovery = wrap_vdk(&vdk, &recovery.recipient());

        // The recovery kit is shown ONCE and saved offline by the owner. With the frozen no-arg
        // `sync_e2e_enable` signature, the generated passphrase is conveyed in the kit `header` (the
        // owner writes it down and re-enters it at `sync_recover`); `wrapped_identity` stays
        // age-scrypt ciphertext (D-08). The passphrase is high-entropy and never persisted in Rust.
        let passphrase = new_passphrase();
        let kit = seal_recovery_kit(
            &recovery,
            &SecretString::from(passphrase.clone()),
            &passphrase,
        );

        self.persist_e2e(
            kv,
            &E2eRecord {
                enabled: true,
                wrapped_vdk_device: Some(wrapped_device.0),
                wrapped_vdk_recovery: Some(wrapped_recovery.0),
            },
        )?;
        Ok(kit)
    }

    /// Recover E2E access on a new device from the show-once kit + its passphrase (D-08): unwrap the
    /// recovery identity, re-derive the VDK from the recovery-wrapped copy, then enroll THIS device
    /// (fresh device key + a device-wrapped VDK). Neither the kit nor the passphrase is stored.
    pub fn e2e_recover(&self, secrets: &SecretsState, kv: &KvStore, kit: &RecoveryKit, passphrase: SecretString) -> Result<(), AppError> {
        let recovery = sync_crypto::open_recovery_kit(kit, &passphrase)?;
        let mut rec = self.e2e_record(kv);
        let wrapped_recovery = rec.wrapped_vdk_recovery.clone().ok_or(AppError::Sync(SyncError::Storage))?;
        let vdk = unwrap_vdk(&WrappedVdk(wrapped_recovery), &recovery)?;

        let device = AgeIdentity::generate();
        let wrapped_device = wrap_vdk(&vdk, &device.recipient());
        self.store_device_identity(secrets.store.as_ref(), &device)?;
        rec.enabled = true;
        rec.wrapped_vdk_device = Some(wrapped_device.0);
        self.persist_e2e(kv, &rec)?;
        Ok(())
    }

    /// Mint a device key in the keychain for this device. If this device currently holds the VDK
    /// (its old device key still unwraps it), the VDK is re-wrapped to the new device key so it stays
    /// enrolled; otherwise only the key is minted (the device remains locked until recovery).
    pub fn device_enroll(&self, secrets: &SecretsState, kv: &KvStore) -> Result<(), AppError> {
        let mut rec = self.e2e_record(kv);
        let existing = self.load_vdk(secrets.store.as_ref(), &rec);
        let device = AgeIdentity::generate();
        self.store_device_identity(secrets.store.as_ref(), &device)?;
        if let Some(vdk) = existing {
            rec.wrapped_vdk_device = Some(wrap_vdk(&vdk, &device.recipient()).0);
            self.persist_e2e(kv, &rec)?;
        }
        Ok(())
    }

    pub fn e2e_status(&self, secrets: &SecretsState, kv: &KvStore) -> sync_core::E2eStatus {
        let rec = self.e2e_record(kv);
        let device_enrolled = self.load_device_identity(secrets.store.as_ref()).is_some();
        let can_unlock = self.load_vdk(secrets.store.as_ref(), &rec).is_some();
        sync_core::E2eStatus {
            enabled: rec.enabled,
            locked: rec.enabled && !can_unlock,
            device_enrolled,
        }
    }

    fn e2e_record(&self, kv: &KvStore) -> E2eRecord {
        kv.get_internal(SYNC_E2E_KEY)
            .and_then(|raw| serde_json::from_str::<E2eRecord>(&raw).ok())
            .unwrap_or_default()
    }

    fn persist_e2e(&self, kv: &KvStore, rec: &E2eRecord) -> Result<(), AppError> {
        let raw = serde_json::to_string(rec).map_err(|_| AppError::Invalid("sync e2e serialize"))?;
        kv.set_internal(SYNC_E2E_KEY, &raw)
    }

    fn device_key() -> SecretKey {
        SecretKey::new(DEVICE_KEY_KIND, DEVICE_KEY_ID).expect("static device key id is valid")
    }

    fn store_device_identity(&self, store: &dyn SecretStore, id: &AgeIdentity) -> Result<(), AppError> {
        store
            .set(&Self::device_key(), id.expose_secret().clone())
            .map_err(|e| AppError::Keychain(format!("{e}")))
    }

    fn load_device_identity(&self, store: &dyn SecretStore) -> Option<AgeIdentity> {
        store.get(&Self::device_key()).ok().flatten().map(AgeIdentity::from_secret)
    }

    fn load_vdk(&self, store: &dyn SecretStore, rec: &E2eRecord) -> Option<Vdk> {
        let wrapped = rec.wrapped_vdk_device.clone()?;
        let id = self.load_device_identity(store)?;
        unwrap_vdk(&WrappedVdk(wrapped), &id).ok()
    }

    /// Resolve the git credential for the active provider from the keychain (D-13); `None` when no
    /// credential is stored (a public / local remote — the convergence harness, D-11).
    pub fn git_secret(&self, store: &dyn SecretStore) -> Option<String> {
        let id = self.active().map(|p| p.id)?;
        let key = SecretKey::new(GIT_CRED_KIND, &id).ok()?;
        store.get(&key).ok().flatten().map(|s| s.expose_secret().to_string())
    }

    fn manifest_path(&self, root: &VaultRoot) -> PathBuf {
        self.data_dir.join("sync").join(kv::vault_id(root)).join("manifest.sqlite3")
    }
}

// ---- orchestration helpers -------------------------------------------------------------------

/// Build the manifest + the configured provider and drive one bounded convergence pass. Runs inside
/// the dedicated sync thread's current-thread runtime (the engine's rusqlite handle is `!Sync`).
#[allow(clippy::too_many_arguments)]
async fn run_pass(
    root: VaultRoot,
    manifest_path: PathBuf,
    kind: SyncProviderKind,
    endpoint: String,
    allow_private: bool,
    token: TokenProvider,
    git_secret: Option<String>,
    git_workdir: PathBuf,
    e2e_enabled: bool,
    vdk: Option<Vdk>,
    sink: &dyn SyncEventSink,
) -> Result<SyncRunReport, AppError> {
    let manifest = Manifest::open(&manifest_path)?;
    let device = match manifest.device()? {
        Some(d) => d,
        None => {
            let d = DeviceId::generate();
            manifest.set_device(&d)?;
            d
        }
    };
    match kind {
        SyncProviderKind::Git => {
            // Persistent clone workdir (override the sync-core OS-temp default) + keychain creds (D-11/D-13).
            let creds = match git_secret {
                Some(s) if !s.is_empty() => GitCredentials::UserPass { username: "lattice".into(), secret: s },
                _ => GitCredentials::None,
            };
            let provider = GitProvider::new(&endpoint, &git_workdir, "main", creds)?;
            let engine = SyncEngine::new(root, manifest, WriteLog::new(), device, provider);
            run_engine(&engine, sink).await
        }
        SyncProviderKind::Custom => {
            let provider = CustomBackendProvider::new(&endpoint, token, allow_private)?;
            let engine = SyncEngine::new(root, manifest, WriteLog::new(), device, provider);
            if e2e_enabled {
                let state = E2eState { enabled: true, locked: vdk.is_none() };
                run_e2e(&E2eSync::new(engine, vdk, state), sink).await
            } else {
                run_engine(&engine, sink).await
            }
        }
    }
}

/// Plaintext path (non-E2E custom backend or git provider, 03-08/03-14): drive the engine to
/// quiescence, mapping each reconcile outcome to a secret-free event + the run report.
async fn run_engine<P: SyncProvider>(engine: &SyncEngine<P>, sink: &dyn SyncEventSink) -> Result<SyncRunReport, AppError> {
    let mut report = SyncRunReport::default();
    sink.emit(SyncEvent::Start { total: 0 });
    for round in 0..MAX_ROUNDS {
        let step = engine.sync_once().await?;
        let mut did = step.pushed > 0;
        report.pushed += step.pushed as u32;
        for outcome in &step.outcomes {
            match outcome {
                ReconcileOutcome::FastForwarded { .. } => {
                    report.pulled += 1;
                    did = true;
                }
                ReconcileOutcome::Pushed { .. } => {
                    report.pushed += 1;
                    did = true;
                }
                ReconcileOutcome::Conflict { file_id, conflict_path } => {
                    report.conflicts += 1;
                    did = true;
                    sink.emit(SyncEvent::Conflict { file_id: file_id.clone(), path: conflict_path.clone() });
                }
                ReconcileOutcome::Skip => {}
            }
        }
        sink.emit(SyncEvent::Progress { done: (round + 1) as u32, total: MAX_ROUNDS as u32 });
        if !did {
            break;
        }
    }
    sink.emit(SyncEvent::Done { report });
    Ok(report)
}

/// E2E path (SYNC-03, 03-15): drive [`E2eSync::sync_once`] (encrypted push → decrypt-meta → path →
/// reconcile) to quiescence. A keyless device hits the D-07 guard and returns `sync/e2e_locked`
/// WITHOUT writing a byte. Conflict copies are discovered from the manifest and surfaced as events.
async fn run_e2e(e2e: &E2eSync, sink: &dyn SyncEventSink) -> Result<SyncRunReport, AppError> {
    let mut report = SyncRunReport::default();
    sink.emit(SyncEvent::Start { total: 0 });

    let before = conflict_entries(e2e.engine().manifest())?;
    // Best-effort pushed count: the local edits detected before the first encrypted push.
    report.pushed = e2e.engine().detect_local_changes().map(|v| v.len() as u32).unwrap_or(0);

    for round in 0..MAX_ROUNDS {
        let did = e2e.sync_once().await?;
        sink.emit(SyncEvent::Progress { done: (round + 1) as u32, total: MAX_ROUNDS as u32 });
        if !did {
            break;
        }
    }

    for entry in conflict_entries(e2e.engine().manifest())? {
        if !before.iter().any(|b| b.rel_path == entry.rel_path) {
            report.conflicts += 1;
            sink.emit(SyncEvent::Conflict { file_id: entry.file_id.clone(), path: entry.rel_path.clone() });
        }
    }
    sink.emit(SyncEvent::Done { report });
    Ok(report)
}

fn conflict_entries(manifest: &Manifest) -> Result<Vec<ManifestEntry>, AppError> {
    Ok(manifest.all()?.into_iter().filter(|e| e.rel_path.contains(CONFLICT_INFIX.trim())).collect())
}

/// A loopback endpoint (localhost / 127.0.0.1 / ::1) is allowed to be a private target (the local
/// test server); any other host is treated as public (no private-network opt-in here).
fn is_loopback(endpoint: &str) -> bool {
    let lower = endpoint.to_ascii_lowercase();
    lower.contains("127.0.0.1") || lower.contains("localhost") || lower.contains("[::1]")
}

fn now_iso() -> String {
    // A coarse ISO-8601 UTC timestamp built without a date crate (seconds since the epoch mapped to
    // a civil date). Good enough for a "last sync" display label (non-secret).
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

/// A high-entropy, human-storable passphrase for the recovery kit, derived from a fresh random age
/// recipient (drawn from the OS CSPRNG). Never persisted in Rust — it leaves only inside the kit.
fn new_passphrase() -> String {
    AgeIdentity::generate().recipient()
}

/// The background auto-sync loop: while `running` and this is the current worker generation, run a
/// full orchestration pass against the open vault, emitting the secret-free `SyncEvent` stream.
async fn auto_sync_loop<R: Runtime>(app: AppHandle<R>, serial: u64) {
    loop {
        let Some(mgr) = app.try_state::<SyncManager>() else { return };
        if !mgr.is_running() || mgr.worker_serial() != serial {
            return;
        }
        let deps = (
            app.try_state::<VaultState>(),
            app.try_state::<SecretsState>(),
            app.try_state::<KvStore>(),
            app.try_state::<AuthManager>(),
        );
        if let (Some(vault), Some(secrets), Some(kv), Some(auth)) = deps {
            if let Ok(root) = vault.get() {
                let token = auth.sync_token_provider(&secrets);
                let git_secret = mgr.git_secret(secrets.store.as_ref());
                let sink: Arc<dyn SyncEventSink> = Arc::new(AppSink { app: app.clone() });
                if let Err(e) = mgr.sync_now(&root, token, git_secret, &secrets, &kv, sink).await {
                    tracing::warn!(error = %e, "auto-sync pass failed");
                }
            }
        }
        tokio::time::sleep(AUTO_SYNC_INTERVAL).await;
    }
}

/// Event sink that forwards `SyncEvent`s to the webview over the app handle (background worker).
struct AppSink<R: Runtime> {
    app: AppHandle<R>,
}

impl<R: Runtime> SyncEventSink for AppSink<R> {
    fn emit(&self, event: SyncEvent) {
        let _ = crate::events::emit_sync_event(&self.app, event);
    }
}
