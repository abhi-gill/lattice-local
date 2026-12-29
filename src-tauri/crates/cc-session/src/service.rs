//! The dashboard service for one app: per-brain settings, the keychain password (set and clear, never read back), and the four
//! dashboard calls. Plain logic over `SettingsStore` and `secrets::SecretStore`, so it is tested without a webview; the Tauri commands
//! in `src-tauri/src/commands/dashboard.rs` are thin wrappers.
//!
//! Nothing here returns the password, the cookie or the server's text: a failure is a fixed reason code (`DashError`).

use crate::session::{password_key, SessionAuth};
use brain_client::cc_client::{
    message_of, validate_origin, CcConfig, CcError, ControlCenterAuth, ControlCenterClient,
    ListPage,
};
use brain_client::dash::{Point, KEEP_DAYS};
use brain_client::dash_sync::{self, DashboardSnapshot};
use brain_client::id::BrainId;
use brain_client::store::BrainStore;
use secrets::{ExposeSecret, SecretStore, SecretString};
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const URL_KEY_PREFIX: &str = "dashboard_cc:";
const MAX_PASSWORD: usize = 1024;
pub const LIST_PAGE: u32 = 50;

/// A setting could not be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsError;

/// Where the control-center URL lives: a small non-secret setting (the app's KV store in production).
pub trait SettingsStore: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str) -> Result<(), SettingsError>;
}

/// A fixed reason code and its fixed message, serialized as `[dashboard/<code>] <message>` like the brain errors.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("[dashboard/{code}] {}", message_of(code))]
pub struct DashError {
    pub code: &'static str,
}

impl DashError {
    pub fn new(code: &'static str) -> Self {
        Self { code }
    }
}

impl From<CcError> for DashError {
    fn from(e: CcError) -> Self {
        Self { code: e.code() }
    }
}

impl Serialize for DashError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

/// What the page may know about one brain's control-center setup. No password, no cookie.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardStatus {
    /// A control-center URL is set (a brain without one shows its MCP view only).
    pub configured: bool,
    pub url: Option<String>,
    /// A password is saved in the keychain (a boolean; there is no way to read it).
    pub password_set: bool,
    /// A login session is held in memory right now.
    pub signed_in: bool,
    /// Why logins are stopped (`bad_password` until the password changes, `rate_limited` for the window), if they are.
    pub blocked: Option<&'static str>,
}

/// The brain facts the service needs, resolved by the caller from the brain's config.
#[derive(Debug, Clone)]
pub struct BrainCtx {
    pub id: BrainId,
    /// `netpolicy::endpoint_fingerprint` of the brain's MCP endpoint (names its `brain.db` on first open).
    pub endpoint_fp: String,
    /// The brain's opt-in for private and loopback addresses.
    pub allow_private: bool,
}

/// The session, the client and the gate one brain's calls go through.
type Live3 = (
    Arc<SessionAuth>,
    ControlCenterClient,
    Arc<tokio::sync::Mutex<()>>,
);

struct Live {
    url: String,
    allow_private: bool,
    auth: Arc<SessionAuth>,
    gate: Arc<tokio::sync::Mutex<()>>,
}

pub struct DashboardService {
    app_data: PathBuf,
    settings: Arc<dyn SettingsStore>,
    secrets: Arc<dyn SecretStore>,
    live: Mutex<HashMap<String, Live>>,
    now: Arc<dyn Fn() -> i64 + Send + Sync>,
    timeout: Duration,
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl DashboardService {
    pub fn new(
        app_data: PathBuf,
        settings: Arc<dyn SettingsStore>,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        Self::with_clock(
            app_data,
            settings,
            secrets,
            Arc::new(unix_now),
            Duration::from_secs(30),
        )
    }

    pub fn with_clock(
        app_data: PathBuf,
        settings: Arc<dyn SettingsStore>,
        secrets: Arc<dyn SecretStore>,
        now: Arc<dyn Fn() -> i64 + Send + Sync>,
        timeout: Duration,
    ) -> Self {
        Self {
            app_data,
            settings,
            secrets,
            live: Mutex::new(HashMap::new()),
            now,
            timeout,
        }
    }

    fn url_key(ctx: &BrainCtx) -> String {
        format!("{URL_KEY_PREFIX}{}", ctx.id)
    }

    fn url_of(&self, ctx: &BrainCtx) -> Option<String> {
        self.settings
            .get(&Self::url_key(ctx))
            .filter(|u| !u.is_empty())
    }

    fn live_map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Live>> {
        self.live.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn password_set(&self, ctx: &BrainCtx) -> bool {
        password_key(ctx.id.as_str())
            .ok()
            .is_some_and(|k| self.secrets.exists(&k).unwrap_or(false))
    }

    pub fn status(&self, ctx: &BrainCtx) -> DashboardStatus {
        let url = self.url_of(ctx);
        let (signed_in, blocked) = match self.live_map().get(ctx.id.as_str()) {
            Some(l) => (l.auth.signed_in(), l.auth.blocked().map(|e| e.code())),
            None => (false, None),
        };
        DashboardStatus {
            configured: url.is_some(),
            url,
            password_set: self.password_set(ctx),
            signed_in,
            blocked,
        }
    }

    /// Set (or, with an empty string, remove) the brain's control-center URL: an https origin, validated like a brain endpoint.
    pub fn set_url(&self, ctx: &BrainCtx, url: &str) -> Result<DashboardStatus, DashError> {
        let url = url.trim();
        let stored = if url.is_empty() {
            String::new()
        } else {
            let base = validate_origin(&CcConfig {
                origin: url.to_string(),
                allow_private_network: ctx.allow_private,
                timeout: self.timeout,
            })
            .map_err(|_| DashError::new("bad_input"))?;
            base.as_str().trim_end_matches('/').to_string()
        };
        self.settings
            .set(&Self::url_key(ctx), &stored)
            .map_err(|_| DashError::new("storage_error"))?;
        self.live_map().remove(ctx.id.as_str());
        Ok(self.status(ctx))
    }

    /// Save the password in the keychain (write-only). One line, no control characters, at most 1024 bytes. Ends any session and any
    /// refusal held for the old password.
    pub fn set_password(
        &self,
        ctx: &BrainCtx,
        value: SecretString,
    ) -> Result<DashboardStatus, DashError> {
        let v = value.expose_secret();
        if v.is_empty() || v.len() > MAX_PASSWORD || v.chars().any(char::is_control) {
            return Err(DashError::new("bad_input"));
        }
        let key = password_key(ctx.id.as_str())?;
        self.secrets
            .set(&key, value)
            .map_err(|_| DashError::new("storage_error"))?;
        if let Some(l) = self.live_map().get(ctx.id.as_str()) {
            l.auth.reset();
        }
        Ok(self.status(ctx))
    }

    pub fn clear_password(&self, ctx: &BrainCtx) -> Result<DashboardStatus, DashError> {
        let key = password_key(ctx.id.as_str())?;
        self.secrets
            .delete(&key)
            .map_err(|_| DashError::new("storage_error"))?;
        if let Some(l) = self.live_map().get(ctx.id.as_str()) {
            l.auth.reset();
        }
        Ok(self.status(ctx))
    }

    fn store(&self, ctx: &BrainCtx) -> Result<BrainStore, DashError> {
        BrainStore::open(&self.app_data, &ctx.id, &ctx.endpoint_fp)
            .map_err(|_| DashError::new("storage_error"))
    }

    /// The cached dashboard (no network): every section with its last good value and age.
    pub fn snapshot(&self, ctx: &BrainCtx) -> Result<DashboardSnapshot, DashError> {
        dash_sync::snapshot(&self.store(ctx)?, (self.now)())
            .map_err(|_| DashError::new("storage_error"))
    }

    /// A series from the cache (no network): `health.<column>` over 7, 28 or 90 days.
    pub fn history(
        &self,
        ctx: &BrainCtx,
        metric: &str,
        days: u32,
    ) -> Result<Vec<Point>, DashError> {
        if !metric.starts_with("health.")
            || metric.len() > 64
            || !matches!(days, 7 | 28 | 90)
            || i64::from(days) > KEEP_DAYS
        {
            return Err(DashError::new("bad_input"));
        }
        self.store(ctx)?
            .dash_points(metric, i64::from(days), (self.now)())
            .map_err(|_| DashError::new("storage_error"))
    }

    /// The session, client and gate for this brain: needs a URL (`not_configured`) and a password (`no_password`) first.
    fn live_for(&self, ctx: &BrainCtx) -> Result<Live3, DashError> {
        let url = self.url_of(ctx).ok_or(DashError::new("not_configured"))?;
        if !self.password_set(ctx) {
            return Err(DashError::new("no_password"));
        }
        let cfg = CcConfig {
            origin: url.clone(),
            allow_private_network: ctx.allow_private,
            timeout: self.timeout,
        };
        let mut map = self.live_map();
        let fresh = !map
            .get(ctx.id.as_str())
            .is_some_and(|l| l.url == url && l.allow_private == ctx.allow_private);
        if fresh {
            let auth = Arc::new(SessionAuth::with_clock(
                &cfg,
                ctx.id.as_str(),
                self.secrets.clone(),
                self.now.clone(),
            )?);
            map.insert(
                ctx.id.as_str().to_string(),
                Live {
                    url,
                    allow_private: ctx.allow_private,
                    auth,
                    gate: Arc::new(tokio::sync::Mutex::new(())),
                },
            );
        }
        let l = map
            .get(ctx.id.as_str())
            .ok_or(DashError::new("storage_error"))?;
        let (auth, gate) = (l.auth.clone(), l.gate.clone());
        drop(map);
        let client = ControlCenterClient::new(&cfg, auth.clone())?;
        Ok((auth, client, gate))
    }

    /// Read the control center and update the cache, then return the cached dashboard. When logins are stopped (a refused password,
    /// the rate limit) nothing is sent and the reason is returned. When nothing at all could be read the reason is returned too; the
    /// cache keeps its last good values with the error marks either way.
    pub async fn refresh(&self, ctx: &BrainCtx) -> Result<DashboardSnapshot, DashError> {
        let (auth, client, gate) = self.live_for(ctx)?;
        let _one_at_a_time = gate.lock().await;
        if let Some(e) = auth.blocked() {
            return Err(e.into());
        }
        let store = self.store(ctx)?;
        let rep = dash_sync::refresh(&store, &client, (self.now)())
            .await
            .map_err(|_| DashError::new("storage_error"))?;
        if rep.read.is_empty() && rep.unavailable.is_empty() && !rep.failed.is_empty() {
            let code = auth.last_failure().map(|e| e.code()).or_else(|| {
                REASON_CODES
                    .iter()
                    .copied()
                    .find(|c| rep.failed.iter().any(|(_, f)| f == c))
            });
            return Err(DashError::new(code.unwrap_or("server_error")));
        }
        dash_sync::snapshot(&store, (self.now)()).map_err(|_| DashError::new("storage_error"))
    }

    /// One page of a list, read live (lists are not cached).
    pub async fn list(
        &self,
        ctx: &BrainCtx,
        kind: &str,
        offset: u64,
    ) -> Result<ListPage, DashError> {
        let (auth, client, gate) = self.live_for(ctx)?;
        let _one_at_a_time = gate.lock().await;
        if let Some(e) = auth.blocked() {
            return Err(e.into());
        }
        Ok(client.list(kind, offset, LIST_PAGE).await?)
    }
}

/// The codes a section's error can carry, so a report's text maps back to one (the cache stores the fixed message).
const REASON_CODES: &[&str] = &[
    "not_configured",
    "no_password",
    "bad_password",
    "rate_limited",
    "session_refused",
    "forbidden",
    "route_missing",
    "server_error",
    "server_not_set_up",
    "timeout",
    "unreachable",
    "tls",
    "malformed",
    "too_large",
    "blocked",
];

/// The production `SettingsStore`: one small JSON file in the app data directory (`dashboard-cc.json`, mode 0600, written through a
/// temp file and renamed). It holds only the control-center URLs, never a password or a cookie.
pub struct FileSettings {
    path: PathBuf,
    cache: Mutex<HashMap<String, String>>,
}

impl FileSettings {
    pub fn open(dir: &std::path::Path) -> Self {
        let path = dir.join("dashboard-cc.json");
        let cache = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<HashMap<String, String>>(&b).ok())
            .unwrap_or_default();
        Self {
            path,
            cache: Mutex::new(cache),
        }
    }
}

impl SettingsStore for FileSettings {
    fn get(&self, key: &str) -> Option<String> {
        self.cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(key)
            .cloned()
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SettingsError> {
        let mut c = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        let mut next = c.clone();
        next.insert(key.to_string(), value.to_string());
        let bytes = serde_json::to_vec(&next).map_err(|_| SettingsError)?;
        let tmp = self.path.with_extension("json.tmp");
        write_private(&tmp, &bytes).map_err(|_| SettingsError)?;
        std::fs::rename(&tmp, &self.path).map_err(|_| SettingsError)?;
        *c = next;
        Ok(())
    }
}

#[cfg(unix)]
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(bytes)
}

#[cfg(not(unix))]
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)
}
