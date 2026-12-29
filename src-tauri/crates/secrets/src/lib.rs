//! OS keychain access, write-only from the webview's perspective.
//!
//! `SecretString` has no `Serialize` impl, so a secret cannot be a Tauri
//! command return type:
//!
//! ```compile_fail
//! let s = secrets::SecretString::from("hunter2-hunter2".to_string());
//! let _ = serde_json::to_string(&s);
//! ```

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub mod chunked;

/// Negative-control mutation (03-05 D-17, AUTH-04, D-13). Compiled ONLY under the off-by-default
/// `neg_token_to_disk` feature; its file I/O lives here (not in `chunked.rs`) so the keychain-only
/// grep gate on `chunked.rs` stays clean. 03-18's `run-negative-controls.sh` enables the feature to
/// prove the keychain-only audit fails.
#[cfg(feature = "neg_token_to_disk")]
mod neg;

pub use secrecy::{ExposeSecret, SecretString};

/// Keychain service name; account is `{kind}:{id}` (id carries the brain id in Phase 4).
pub const SERVICE: &str = "app.lattice";

/// Process-global redactor hook. The app wires this to `redact::Registry::register` at startup so
/// every secret value the chunking layer stores or loads is scrubbed from logs (T-03-06-1). The
/// `secrets` crate stays decoupled from `redact` (no dependency); registration is a no-op until the
/// app installs a redactor. The `chunked::{set,get}` signatures pinned by the 03-05 RED suite take
/// no registry argument, so this global hook is how per-chunk redaction is honored (see 03-06).
type Redactor = Box<dyn Fn(&str) + Send + Sync + 'static>;
static REDACTOR: OnceLock<Redactor> = OnceLock::new();

/// Install the global redactor. Only the first call wins (returns `true`); later calls are ignored
/// (returns `false`) so a second init cannot silently swap the scrubber.
pub fn set_redactor<F>(f: F) -> bool
where
    F: Fn(&str) + Send + Sync + 'static,
{
    REDACTOR.set(Box::new(f)).is_ok()
}

/// Feed a secret value to the installed redactor, if any. No-op when unset.
pub(crate) fn redact_value(value: &str) {
    if let Some(r) = REDACTOR.get() {
        r(value);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("invalid secret key: kind and id must be non-empty and contain no ':'")]
    InvalidKey,
    /// Backend message; never contains the secret value.
    #[error("backend: {0}")]
    Backend(String),
}

pub type Result<T> = std::result::Result<T, SecretError>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SecretKey {
    kind: String,
    id: String,
}

impl SecretKey {
    pub fn new(kind: &str, id: &str) -> Result<Self> {
        let bad = |s: &str| s.trim().is_empty() || s.contains(':');
        if bad(kind) || bad(id) {
            return Err(SecretError::InvalidKey);
        }
        Ok(Self { kind: kind.into(), id: id.into() })
    }
    pub fn service(&self) -> &'static str {
        SERVICE
    }
    pub fn account(&self) -> String {
        format!("{}:{}", self.kind, self.id)
    }
    /// Numbered sibling key for chunk `n`: account `{kind}:{id}#{n}` (03-06 chunking scheme).
    pub(crate) fn chunk(&self, n: usize) -> SecretKey {
        SecretKey { kind: self.kind.clone(), id: format!("{}#{}", self.id, n) }
    }
    /// True if this key's id already contains the `#` chunk separator — a collision with the
    /// numbered-entry scheme, so chunked `set` rejects it (03-06).
    pub(crate) fn id_has_separator(&self) -> bool {
        self.id.contains('#')
    }
}

pub trait SecretStore: Send + Sync {
    fn set(&self, key: &SecretKey, value: SecretString) -> Result<()>;
    /// Rust-internal only (Phase 3/4 HTTP use). NEVER exposed as a command.
    fn get(&self, key: &SecretKey) -> Result<Option<SecretString>>;
    fn delete(&self, key: &SecretKey) -> Result<()>;
    fn exists(&self, key: &SecretKey) -> Result<bool> {
        Ok(self.get(key)?.is_some())
    }
}

/// In-memory store for tests/CI.
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, String>>);

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for MemoryStore {
    fn set(&self, key: &SecretKey, value: SecretString) -> Result<()> {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key.account(), value.expose_secret().to_string());
        Ok(())
    }
    fn get(&self, key: &SecretKey) -> Result<Option<SecretString>> {
        Ok(self
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&key.account())
            .map(|s| SecretString::from(s.clone())))
    }
    fn delete(&self, key: &SecretKey) -> Result<()> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).remove(&key.account());
        Ok(())
    }
}

/// OS keychain-backed store (macOS Keychain / Windows Credential Manager).
#[derive(Default)]
pub struct KeyringStore;

impl KeyringStore {
    pub fn new() -> Self {
        Self
    }
    fn entry(key: &SecretKey) -> Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, &key.account()).map_err(be)
    }
}

fn be(e: keyring::Error) -> SecretError {
    SecretError::Backend(e.to_string())
}

impl SecretStore for KeyringStore {
    fn set(&self, key: &SecretKey, value: SecretString) -> Result<()> {
        Self::entry(key)?.set_password(value.expose_secret()).map_err(be)
    }
    fn get(&self, key: &SecretKey) -> Result<Option<SecretString>> {
        match Self::entry(key)?.get_password() {
            Ok(p) => Ok(Some(SecretString::from(p))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(be(e)),
        }
    }
    fn delete(&self, key: &SecretKey) -> Result<()> {
        match Self::entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(be(e)),
        }
    }
    /// On macOS, query Keychain attributes (`kSecReturnAttributes` without `kSecReturnData`) so
    /// presence checks (`brain_list`, `dashboard_status`, `notifications_get`, `secret_exists`)
    /// never read secret bytes and never trigger a macOS Keychain password / "Always Allow" dialog.
    #[cfg(target_os = "macos")]
    fn exists(&self, key: &SecretKey) -> Result<bool> {
        // Ensure keyring's default macOS Keychain store is initialized before searching.
        if let Err(e) = keyring::Entry::store_status() {
            return Err(SecretError::Backend(e.to_string()));
        }
        let account = key.account();
        let spec = HashMap::from([("service", SERVICE), ("user", account.as_str())]);
        match keyring_core::Entry::search(&spec) {
            Ok(matches) => Ok(!matches.is_empty()),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(e) => Err(be(e)),
        }
    }
}
