//! `AuthManager` managed state (03-16) — the Rust-core home of sign-in.
//!
//! Tokens live ONLY in the OS keychain (D-13, AUTH-04): the built-in account client and the OIDC/
//! OAuth2 PKCE loopback flow both store their [`auth::TokenBundle`] through the keychain-only
//! [`auth::TokenStore`], and NO command ever returns a token — the webview sees only a secret-free
//! [`AuthStatus`] + editable, secret-free preset/issuer metadata (D-10). OAuth progress is reported
//! as `auth:phase` events carrying a provider id + a phase word only (started/waiting/success/
//! failed/cancelled), reusing the brain-client single-flight + event discipline (04-25).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde::{Deserialize, Serialize};

use crate::commands::external::{validate_external_url, Opener, OpenerState, SystemOpener};
use crate::error::AppError;
use crate::events::emit_auth_phase;
use crate::kv::KvStore;
use crate::state::SecretsState;
use auth::{
    account_create, account_login, default_presets, logout, AuthKind, AuthPresetSummary,
    AuthProviderSummary, AuthStatus, IssuerConfig, OidcFlow, OidcPreset, AUTH_SECRET_KIND,
};
use secrets::{ExposeSecret, SecretKey, SecretString};
use serde_json::Value;
use sync_core::TokenProvider;
use tauri::{AppHandle, Manager, Runtime};

/// Rust-only reserved KV keys (`_` prefix is webview-reserved, see `kv.rs`).
pub const AUTH_ACCOUNT_KEY: &str = "_auth_account";
pub const AUTH_PRESETS_KEY: &str = "_auth_presets";
pub const AUTH_ISSUERS_KEY: &str = "_auth_issuers";

/// The signed-in account/provider, persisted secret-free (the TOKEN is keychain-only, D-13).
#[derive(Clone, Debug, Serialize, Deserialize)]
struct AccountRecord {
    /// Stable keychain key id (`sync-auth:<key_id>`) under which the token bundle lives.
    key_id: String,
    kind: AuthKind,
    subject: Option<String>,
}

/// A custom OIDC issuer the user added (AUTH-03), with the stable id used as its keychain key id.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct StoredIssuer {
    id: String,
    config: IssuerConfig,
}

/// One running sign-in (single-flight). Dropping/aborting the task tears down the loopback listener.
struct FlowHandle {
    serial: u64,
    provider_id: String,
    task: tauri::async_runtime::JoinHandle<()>,
}

/// Managed auth state: editable presets + custom issuers (secret-free, D-10), the signed-in account
/// record, and the single in-flight OAuth sign-in.
pub struct AuthManager {
    #[allow(dead_code)]
    data_dir: PathBuf,
    presets: RwLock<Vec<OidcPreset>>,
    issuers: RwLock<Vec<StoredIssuer>>,
    account: RwLock<Option<AccountRecord>>,
    flow: Mutex<Option<FlowHandle>>,
    flow_seq: AtomicU64,
    issuer_seq: AtomicU64,
}

impl AuthManager {
    pub fn load(kv: &KvStore, data_dir: impl Into<PathBuf>) -> Self {
        let presets = kv
            .get_internal(AUTH_PRESETS_KEY)
            .and_then(|raw| serde_json::from_str::<Vec<OidcPreset>>(&raw).ok())
            .unwrap_or_else(default_presets);
        let issuers: Vec<StoredIssuer> = kv
            .get_internal(AUTH_ISSUERS_KEY)
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let account = kv
            .get_internal(AUTH_ACCOUNT_KEY)
            .and_then(|raw| serde_json::from_str::<AccountRecord>(&raw).ok());
        let issuer_seq = issuers.len() as u64;
        Self {
            data_dir: data_dir.into(),
            presets: RwLock::new(presets),
            issuers: RwLock::new(issuers),
            account: RwLock::new(account),
            flow: Mutex::new(None),
            flow_seq: AtomicU64::new(0),
            issuer_seq: AtomicU64::new(issuer_seq),
        }
    }

    // ---- status + built-in account (D-09) ----------------------------------------------------

    /// Current sign-in status: signed in only when an account record exists AND its token is still
    /// in the keychain. Secret-free (booleans + subject id only).
    pub fn status(&self, secrets: &SecretsState) -> AuthStatus {
        let acct = self.account.read().unwrap_or_else(|p| p.into_inner()).clone();
        match acct {
            Some(a) if self.token_exists(secrets, &a.key_id) => {
                AuthStatus { signed_in: true, kind: a.kind, subject: a.subject }
            }
            _ => AuthStatus { signed_in: false, kind: AuthKind::Account, subject: None },
        }
    }

    /// Create a built-in account (AUTH-01, D-09) then sign in; the token lands keychain-only.
    pub async fn account_create(
        &self,
        kv: &KvStore,
        secrets: &SecretsState,
        server_url: &str,
        username: &str,
        password: SecretString,
    ) -> Result<AuthStatus, AppError> {
        let status = account_create(server_url, username, password, secrets.store.clone(), secrets.registry.clone()).await?;
        self.remember_account(kv, username, &status);
        Ok(status)
    }

    /// Sign in to a built-in account (AUTH-01, D-09); the opaque token lands keychain-only.
    pub async fn account_login(
        &self,
        kv: &KvStore,
        secrets: &SecretsState,
        server_url: &str,
        username: &str,
        password: SecretString,
    ) -> Result<AuthStatus, AppError> {
        let status = account_login(server_url, username, password, secrets.store.clone(), secrets.registry.clone()).await?;
        self.remember_account(kv, username, &status);
        Ok(status)
    }

    /// Sign out: clear the keychain token for the current account and forget the record.
    pub fn logout(&self, kv: &KvStore, secrets: &SecretsState) -> Result<(), AppError> {
        if let Some(a) = self.account.read().unwrap_or_else(|p| p.into_inner()).clone() {
            logout(secrets.store.clone(), secrets.registry.clone(), &a.key_id)?;
        }
        *self.account.write().unwrap_or_else(|p| p.into_inner()) = None;
        let _ = kv.set_internal(AUTH_ACCOUNT_KEY, "null");
        Ok(())
    }

    fn remember_account(&self, kv: &KvStore, key_id: &str, status: &AuthStatus) {
        let rec = AccountRecord { key_id: key_id.to_string(), kind: status.kind, subject: status.subject.clone() };
        if let Ok(raw) = serde_json::to_string(&rec) {
            let _ = kv.set_internal(AUTH_ACCOUNT_KEY, &raw);
        }
        *self.account.write().unwrap_or_else(|p| p.into_inner()) = Some(rec);
    }

    // ---- editable presets + custom issuers (secret-free, D-10) -------------------------------

    pub fn preset_list(&self) -> Vec<AuthPresetSummary> {
        self.presets
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|p| AuthPresetSummary {
                id: p.id.clone(),
                name: p.name.clone(),
                issuer_url: p.issuer_url.clone(),
                client_id: p.client_id.clone(),
                has_client_id: !p.client_id.is_empty(),
                scopes: p.scopes.clone(),
                kind: preset_kind(&p.id),
            })
            .collect()
    }

    /// Add or edit a custom OIDC issuer (AUTH-03) / an edited preset's issuer config. Secret-free:
    /// issuer URL + a BYO public `client_id` + scopes — never a client secret (public PKCE client).
    pub fn provider_set(&self, kv: &KvStore, config: IssuerConfig) -> Result<AuthProviderSummary, AppError> {
        if config.issuer_url.trim().is_empty() {
            return Err(AppError::Invalid("issuer url is required"));
        }
        let mut g = self.issuers.write().unwrap_or_else(|p| p.into_inner());
        let id = match g.iter().find(|s| s.config.issuer_url == config.issuer_url) {
            Some(existing) => existing.id.clone(),
            None => {
                let n = self.issuer_seq.fetch_add(1, Ordering::SeqCst) + 1;
                format!("issuer-{n}")
            }
        };
        let name = issuer_display_name(&config.issuer_url);
        match g.iter_mut().find(|s| s.id == id) {
            Some(slot) => slot.config = config.clone(),
            None => g.push(StoredIssuer { id: id.clone(), config: config.clone() }),
        }
        Self::persist_issuers(kv, &g)?;
        Ok(AuthProviderSummary { id, name, issuer_url: config.issuer_url, kind: AuthKind::Oidc })
    }

    pub fn provider_remove(&self, kv: &KvStore, provider_id: &str) -> Result<(), AppError> {
        let mut g = self.issuers.write().unwrap_or_else(|p| p.into_inner());
        let before = g.len();
        g.retain(|s| s.id != provider_id);
        if g.len() == before {
            return Err(AppError::Invalid("unknown auth provider"));
        }
        Self::persist_issuers(kv, &g)
    }

    fn persist_issuers(kv: &KvStore, g: &[StoredIssuer]) -> Result<(), AppError> {
        let raw = serde_json::to_string(g).map_err(|_| AppError::Invalid("auth issuers serialize"))?;
        kv.set_internal(AUTH_ISSUERS_KEY, &raw)
    }

    /// Resolve a provider id to (issuer config, kind, keychain key id). A preset id or a custom
    /// issuer id both resolve; the client_id must be filled (D-10, public PKCE client).
    fn resolve(&self, provider_id: &str) -> Result<(IssuerConfig, AuthKind), AppError> {
        if let Some(p) = self.presets.read().unwrap_or_else(|p| p.into_inner()).iter().find(|p| p.id == provider_id) {
            if p.client_id.trim().is_empty() {
                return Err(AppError::Invalid("provider client_id is not set"));
            }
            return Ok((
                IssuerConfig { issuer_url: p.issuer_url.clone(), client_id: p.client_id.clone(), scopes: p.scopes.clone() },
                preset_kind(&p.id),
            ));
        }
        if let Some(s) = self.issuers.read().unwrap_or_else(|p| p.into_inner()).iter().find(|s| s.id == provider_id) {
            if s.config.client_id.trim().is_empty() {
                return Err(AppError::Invalid("provider client_id is not set"));
            }
            return Ok((s.config.clone(), AuthKind::Oidc));
        }
        Err(AppError::Invalid("unknown auth provider"))
    }

    // ---- OAuth / OIDC sign-in (AUTH-02/03, single-flight + phase events) ---------------------

    /// Start a PKCE loopback sign-in for `provider_id`, opening the system browser via the validated
    /// opener and emitting `auth:phase {provider_id, phase}`. The token lands keychain-only; nothing
    /// token-shaped crosses back (D-13). Mirrors the brain-client OAuth single-flight discipline.
    pub async fn oauth_begin<R: Runtime>(&self, app: &AppHandle<R>, secrets: &SecretsState, provider_id: &str) -> Result<(), AppError> {
        // Resolve first so an unknown/unconfigured provider errors WITHOUT emitting a phase.
        let (config, kind) = self.resolve(provider_id)?;
        if self.flow.lock().unwrap_or_else(|p| p.into_inner()).is_some() {
            return Err(AppError::Invalid("a sign-in is already in progress"));
        }

        let _ = emit_auth_phase(app, provider_id, "started");
        let store = secrets.store.clone();
        let registry = secrets.registry.clone();
        let begin = match kind {
            AuthKind::OAuth2 => OidcFlow::begin_oauth2(&config, store, registry, provider_id).await,
            _ => OidcFlow::begin(&config, store, registry, provider_id).await,
        };
        let flow = match begin {
            Ok(f) => f,
            Err(e) => {
                let _ = emit_auth_phase(app, provider_id, "failed");
                return Err(e.into());
            }
        };

        // Open the authorization URL through the same scheme validation as `open_external`.
        let url = flow.authorize_url().to_string();
        if let Err(e) = open_url(app, &url) {
            let _ = emit_auth_phase(app, provider_id, "failed");
            return Err(e);
        }
        let _ = emit_auth_phase(app, provider_id, "waiting");

        let serial = self.flow_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let (app2, pid, kv_pid) = (app.clone(), provider_id.to_string(), provider_id.to_string());
        let task = tauri::async_runtime::spawn(async move {
            let res = flow.wait().await;
            let Some(mgr) = app2.try_state::<AuthManager>() else { return };
            // Only the current flow generation reports / clears itself (a cancel replaced it).
            {
                let mut g = mgr.flow.lock().unwrap_or_else(|p| p.into_inner());
                match g.as_ref() {
                    Some(f) if f.serial == serial => {
                        *g = None;
                    }
                    _ => return, // cancelled or superseded: the canceller already reported it
                }
            }
            match res {
                Ok(status) => {
                    if let Some(kv) = app2.try_state::<KvStore>() {
                        mgr.remember_account(&kv, &kv_pid, &status);
                    }
                    let _ = emit_auth_phase(&app2, &pid, "success");
                }
                Err(_) => {
                    let _ = emit_auth_phase(&app2, &pid, "failed");
                }
            }
        });
        *self.flow.lock().unwrap_or_else(|p| p.into_inner()) = Some(FlowHandle { serial, provider_id: provider_id.to_string(), task });
        Ok(())
    }

    /// Cancel the running sign-in, if any (nothing running is not an error). Aborts the loopback
    /// listener and emits `cancelled`.
    pub fn oauth_cancel<R: Runtime>(&self, app: &AppHandle<R>) -> Result<(), AppError> {
        if let Some(f) = self.flow.lock().unwrap_or_else(|p| p.into_inner()).take() {
            f.task.abort();
            let _ = emit_auth_phase(app, &f.provider_id, "cancelled");
        }
        Ok(())
    }

    // ---- token injection for sync (keychain read stays in Rust, D-13) ------------------------

    /// A [`TokenProvider`] that reads the signed-in account's Bearer token from the keychain on each
    /// call and injects it into the sync-core custom provider — the token never crosses to the
    /// webview, and the provider stays credential-agnostic.
    pub fn sync_token_provider(&self, secrets: &SecretsState) -> TokenProvider {
        let key_id = self.account.read().unwrap_or_else(|p| p.into_inner()).as_ref().map(|a| a.key_id.clone());
        let store = secrets.store.clone();
        Arc::new(move || {
            let Some(kid) = &key_id else { return String::new() };
            let Ok(key) = SecretKey::new(AUTH_SECRET_KIND, kid) else { return String::new() };
            match store.get(&key) {
                Ok(Some(raw)) => serde_json::from_str::<Value>(raw.expose_secret())
                    .ok()
                    .and_then(|v| v.get("access").and_then(Value::as_str).map(str::to_string))
                    .unwrap_or_default(),
                _ => String::new(),
            }
        })
    }

    fn token_exists(&self, secrets: &SecretsState, key_id: &str) -> bool {
        SecretKey::new(AUTH_SECRET_KIND, key_id)
            .ok()
            .and_then(|k| secrets.store.get(&k).ok().flatten())
            .is_some()
    }
}

/// GitHub is OAuth2-only (no OIDC discovery / id_token, Pitfall 7); everything else is OIDC.
fn preset_kind(preset_id: &str) -> AuthKind {
    if preset_id == "github" {
        AuthKind::OAuth2
    } else {
        AuthKind::Oidc
    }
}

fn issuer_display_name(issuer_url: &str) -> String {
    issuer_url
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or(issuer_url)
        .to_string()
}

/// Open `url` in the system browser through the same scheme validation as `open_external` (https or
/// loopback http); tests swap the launcher through the managed [`OpenerState`].
fn open_url<R: Runtime>(app: &AppHandle<R>, url: &str) -> Result<(), AppError> {
    let valid = validate_external_url(url)?;
    match app.try_state::<OpenerState>() {
        Some(o) => o.0.open(valid),
        None => SystemOpener.open(valid),
    }
}
