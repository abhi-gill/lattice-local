//! Managed app state. The vault root is set only by the Rust-side native dialog (D-07).

use crate::error::AppError;
use std::sync::Mutex;
use vault_fs::VaultRoot;

#[derive(Default)]
pub struct VaultState(pub Mutex<Option<VaultRoot>>);

impl VaultState {
    pub fn set(&self, root: VaultRoot) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(root);
    }

    pub fn get(&self) -> Result<VaultRoot, AppError> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone().ok_or(AppError::NoVault)
    }
}

/// Echo-suppression table of our own writes (path -> sha), consumed by the watcher.
#[derive(Default)]
pub struct WriteLogState(pub std::sync::Arc<vault_fs::WriteLog>);

/// Keeps the active vault watcher alive; replaced (and so stopped) when another vault opens.
#[derive(Default)]
pub struct WatcherState(pub Mutex<Option<crate::watcher::VaultWatcher>>);

/// How `vault_trash` disposes of entries (OS trash in production).
pub struct TrashState(pub std::sync::Arc<dyn vault_fs::Trasher + Send + Sync>);

/// Secret storage and the log-redaction registry. Never serialized to the webview.
pub struct SecretsState {
    pub store: std::sync::Arc<dyn secrets::SecretStore>,
    pub registry: redact::Registry,
    /// Keeps the non-blocking log writer flushing.
    pub log_guard: Mutex<Option<tracing_appender::non_blocking::WorkerGuard>>,
}

impl SecretsState {
    pub fn new(store: std::sync::Arc<dyn secrets::SecretStore>, registry: redact::Registry) -> Self {
        Self { store, registry, log_guard: Mutex::new(None) }
    }

    /// Production backend: OS keychain; `LATTICE_SECRET_BACKEND=memory` for tests/CI only.
    pub fn from_env(registry: redact::Registry) -> Self {
        let store: std::sync::Arc<dyn secrets::SecretStore> =
            if std::env::var("LATTICE_SECRET_BACKEND").as_deref() == Ok("memory") {
                std::sync::Arc::new(secrets::MemoryStore::new())
            } else {
                std::sync::Arc::new(secrets::KeyringStore::new())
            };
        Self::new(store, registry)
    }
}
