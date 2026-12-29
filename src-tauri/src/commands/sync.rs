//! Sync command surface (Phase 3, D-03): the 12 `sync_*` commands. 03-04 registered them once as
//! typed stubs; 03-16 fills the BODIES only — it never touches commands.list, capabilities, the
//! isolation ALLOWED list, or generate_handler! (the privilege boundary is fixed, D-03). The added
//! params are only managed-state handles (`State<SyncManager>`, the vault/secrets/kv/auth states)
//! and, where a background worker or a Channel is needed, an `AppHandle`/`Channel` — no new
//! secret-shaped name, no secret return type.
//!
//! Secret posture (D-05/D-06/D-13): every command delegates to the managed [`SyncManager`], which
//! keeps all net/crypto/secrets in Rust. The account Bearer token and git credential are read from
//! the keychain HERE (the Tauri layer) and injected into the providers; the VDK never crosses to the
//! webview. The ONE secret-bearing value the surface returns is the show-once, passphrase-wrapped
//! [`RecoveryKit`] from `sync_e2e_enable` (ciphertext, D-08).

use crate::auth_state::AuthManager;
use crate::error::AppError;
use crate::kv::KvStore;
use crate::state::{SecretsState, VaultState};
use crate::sync_state::{SyncEventSink, SyncManager};
use secrets::SecretString;
use sync_core::{
    ConflictEntry, E2eStatus, SyncEvent, SyncProviderConfig, SyncProviderSummary, SyncRunReport,
    SyncStatus,
};
use sync_crypto::RecoveryKit;
use tauri::ipc::Channel;
use tauri::{AppHandle, Runtime, State};

/// Forwards the `sync_now` progress stream to the IPC [`Channel`]; carries only counts, opaque file
/// ids and client-side display paths (D-06) — never bytes or keys.
struct ChannelSink(Channel<SyncEvent>);

impl SyncEventSink for ChannelSink {
    fn emit(&self, event: SyncEvent) {
        let _ = self.0.send(event);
    }
}

#[tauri::command]
pub async fn sync_status(sync: State<'_, SyncManager>) -> Result<SyncStatus, AppError> {
    Ok(sync.status())
}

#[tauri::command]
pub async fn sync_provider_list(sync: State<'_, SyncManager>) -> Result<Vec<SyncProviderSummary>, AppError> {
    Ok(sync.provider_list())
}

#[tauri::command]
pub async fn sync_provider_set(
    config: SyncProviderConfig,
    sync: State<'_, SyncManager>,
    kv: State<'_, KvStore>,
) -> Result<SyncProviderSummary, AppError> {
    sync.provider_set(&kv, config)
}

#[tauri::command]
pub async fn sync_provider_remove(
    provider_id: String,
    sync: State<'_, SyncManager>,
    kv: State<'_, KvStore>,
) -> Result<(), AppError> {
    sync.provider_remove(&kv, &provider_id)
}

#[tauri::command]
pub async fn sync_start<R: Runtime>(app: AppHandle<R>, sync: State<'_, SyncManager>) -> Result<(), AppError> {
    sync.start(&app);
    Ok(())
}

#[tauri::command]
pub async fn sync_pause(sync: State<'_, SyncManager>) -> Result<(), AppError> {
    sync.pause();
    Ok(())
}

/// Runs one sync pass; progress streams over `on_event` ([`SyncEvent`]). The Channel carries no
/// plaintext content — opaque file ids, client-side display paths, and counts only (D-06). The
/// account token + git credential are keychain-resolved here and injected into the provider (D-13).
#[tauri::command]
pub async fn sync_now(
    on_event: Channel<SyncEvent>,
    sync: State<'_, SyncManager>,
    vault: State<'_, VaultState>,
    secrets: State<'_, SecretsState>,
    kv: State<'_, KvStore>,
    auth: State<'_, AuthManager>,
) -> Result<SyncRunReport, AppError> {
    let root = vault.get()?;
    let token = auth.sync_token_provider(&secrets);
    let git_secret = sync.git_secret(secrets.store.as_ref());
    let sink: std::sync::Arc<dyn SyncEventSink> = std::sync::Arc::new(ChannelSink(on_event));
    sync.sync_now(&root, token, git_secret, &secrets, &kv, sink).await
}

#[tauri::command]
pub async fn sync_conflicts_list(
    sync: State<'_, SyncManager>,
    vault: State<'_, VaultState>,
) -> Result<Vec<ConflictEntry>, AppError> {
    let root = vault.get()?;
    sync.conflicts_list(&root)
}

/// Enables E2E for the vault and returns the show-once, passphrase-wrapped [`RecoveryKit`] (D-08).
/// This is the ONLY sync command that returns a secret-bearing value, and even then the kit's
/// identity is ciphertext (age scrypt), never a bare secret.
#[tauri::command]
pub async fn sync_e2e_enable(
    sync: State<'_, SyncManager>,
    secrets: State<'_, SecretsState>,
    kv: State<'_, KvStore>,
) -> Result<RecoveryKit, AppError> {
    sync.e2e_enable(&secrets, &kv)
}

#[tauri::command]
pub async fn sync_e2e_status(
    sync: State<'_, SyncManager>,
    secrets: State<'_, SecretsState>,
    kv: State<'_, KvStore>,
) -> Result<E2eStatus, AppError> {
    Ok(sync.e2e_status(&secrets, &kv))
}

/// Recovers E2E access on a new device from the recovery kit. `kit` + `passphrase` are params (not a
/// command name): the passphrase unwraps the kit's age identity → re-derives the VDK (D-08). Neither
/// value is stored client-side or returned. `kit` is the JSON-serialized show-once [`RecoveryKit`].
#[tauri::command]
pub async fn sync_recover(
    kit: String,
    passphrase: String,
    sync: State<'_, SyncManager>,
    secrets: State<'_, SecretsState>,
    kv: State<'_, KvStore>,
) -> Result<(), AppError> {
    let kit: RecoveryKit = serde_json::from_str(&kit).map_err(|_| AppError::Invalid("recovery kit"))?;
    sync.e2e_recover(&secrets, &kv, &kit, SecretString::from(passphrase))
}

#[tauri::command]
pub async fn sync_device_enroll(
    sync: State<'_, SyncManager>,
    secrets: State<'_, SecretsState>,
    kv: State<'_, KvStore>,
) -> Result<(), AppError> {
    sync.device_enroll(&secrets, &kv)
}
