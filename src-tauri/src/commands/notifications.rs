//! Settings surface for notification channels (LCC-17): the registry, the server, a test per channel, and the Mac notifier.
//! Thin wrappers: the logic and tests are in `crate::alerts` and the `ntfy-channels` crate (tested without a webview).
//!
//! The access credential has no command here. It is written and cleared with the existing write-only `secret_set` /
//! `secret_delete` under keychain kind `ntfy` and id = the server's host (the view says which), and only its presence is
//! ever reported back. No command name contains "token".

use crate::alerts::{self, AlertEngine, NotificationsView, TestOutcome};
use crate::commands::fleet::FleetBridge;
use crate::error::AppError;
use crate::kv::KvStore;
use crate::state::SecretsState;
use ntfy_channels::macos::{self, Status};
use ntfy_channels::ChannelId;
use serde::{Deserialize, Serialize};
use tauri::State;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInput {
    pub server: String,
    pub allow_private_network: bool,
}

#[derive(Deserialize)]
pub struct ChannelInput {
    pub id: String,
    pub enabled: bool,
    pub topic: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteOutcome {
    pub config_path: String,
    pub backed_up: bool,
    pub status: Status,
}

fn channel(id: &str) -> Result<ChannelId, AppError> {
    ChannelId::parse(id).ok_or_else(|| AppError::Alerts("unknown channel".to_string()))
}

fn restart(kv: &KvStore, secrets: &SecretsState, bridge: &FleetBridge) -> NotificationsView {
    bridge.set_alerts(AlertEngine::start(
        kv,
        secrets.store.clone(),
        secrets.registry.clone(),
    ));
    alerts::view(kv, &secrets.store, bridge.alerts_active())
}

/// The saved registry (migrating the old single-topic config on first read) plus `credentialHost`, `credentialSet` and `active`.
/// Rejects when the stored registry is not valid JSON, instead of showing blank defaults that every save would then refuse.
#[tauri::command]
pub fn notifications_get(
    kv: State<'_, KvStore>,
    secrets: State<'_, SecretsState>,
    bridge: State<'_, FleetBridge>,
) -> Result<NotificationsView, AppError> {
    alerts::stored(&kv).map_err(AppError::Alerts)?;
    Ok(alerts::view(&kv, &secrets.store, bridge.alerts_active()))
}

/// Validate (the registry rules plus the brains' address policy), save, restart the sender. The error string is shown inline.
#[tauri::command]
pub fn notifications_server_set(
    input: ServerInput,
    kv: State<'_, KvStore>,
    secrets: State<'_, SecretsState>,
    bridge: State<'_, FleetBridge>,
) -> Result<NotificationsView, AppError> {
    let next = alerts::stored(&kv)
        .and_then(|n| n.with_server(&input.server, input.allow_private_network))
        .map_err(AppError::Alerts)?;
    alerts::save(&kv, &next).map_err(AppError::Alerts)?;
    Ok(restart(&kv, &secrets, &bridge))
}

/// Set one channel (enabled, topic) by id; validate, save, restart the sender.
#[tauri::command]
pub fn notifications_channel_set(
    input: ChannelInput,
    kv: State<'_, KvStore>,
    secrets: State<'_, SecretsState>,
    bridge: State<'_, FleetBridge>,
) -> Result<NotificationsView, AppError> {
    let id = channel(&input.id)?;
    let next = alerts::stored(&kv)
        .and_then(|n| n.with_channel(id, input.enabled, &input.topic))
        .map_err(AppError::Alerts)?;
    alerts::save(&kv, &next).map_err(AppError::Alerts)?;
    Ok(restart(&kv, &secrets, &bridge))
}

/// Send one test message to a channel with the saved server and stored credential. A failed send is a normal answer
/// (`ok: false`), not an error.
#[tauri::command]
pub async fn notifications_test(
    channel: String,
    kv: State<'_, KvStore>,
    secrets: State<'_, SecretsState>,
) -> Result<TestOutcome, AppError> {
    let id = self::channel(&channel)?;
    alerts::run_test(&kv, &secrets.store, &secrets.registry, id)
        .await
        .map_err(AppError::Alerts)
}

/// The "Simulate blocked agent" check: a real blocked then cleared alert, through the same sender as a real one, on attention
/// and then status. One outcome per step; a channel that is off sends nothing and its step says so. The sends are real, so
/// the check reaches the saved server; the tests use a fake transport.
#[tauri::command]
pub async fn notifications_simulate_blocked(
    kv: State<'_, KvStore>,
    secrets: State<'_, SecretsState>,
) -> Result<Vec<alerts::SimulatedOutcome>, AppError> {
    alerts::run_simulated_blocked(&kv, &secrets.store, &secrets.registry)
        .await
        .map_err(AppError::Alerts)
}

#[cfg(target_os = "macos")]
fn home() -> Result<std::path::PathBuf, AppError> {
    std::env::var("HOME")
        .map(std::path::PathBuf::from)
        .map_err(|_| AppError::Invalid("HOME"))
}

/// Is an `ntfy-macos` process running? (`pgrep -x`; any failure is "no".)
#[cfg(target_os = "macos")]
fn notifier_running() -> bool {
    std::process::Command::new("/usr/bin/pgrep")
        .args(["-x", "ntfy-macos"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Does the ntfy-macos keychain hold a token for this server? Presence only: `security find-generic-password` with the
/// arguments from `macos::presence_args` (no `-w`, which prints the secret, and no `-g`). Its exit status is the answer and
/// its output is discarded, so the token never reaches this process. A query that cannot run counts as "no".
#[cfg(target_os = "macos")]
fn notifier_has_credential(server: &str) -> bool {
    std::process::Command::new("/usr/bin/security")
        .args(macos::presence_args(server))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Mac only: where the config is, whether a `.bak` exists, whether the app is installed and running, and whether the notifier
/// has a token for the saved server (asked only when a server is saved). Other platforms: `supported: false`.
#[tauri::command]
pub fn notifier_status(kv: State<'_, KvStore>) -> Result<Status, AppError> {
    #[cfg(target_os = "macos")]
    {
        let home = home()?;
        let server = alerts::stored(&kv).map(|n| n.server).unwrap_or_default();
        let credential = (!server.is_empty()).then(|| notifier_has_credential(&server));
        Ok(macos::status(
            &home,
            std::path::Path::new("/Applications"),
            &notifier_running,
            credential,
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = &kv;
        Ok(macos::unsupported())
    }
}

/// Mac only: write `~/.config/ntfy-macos/config.yml` from the saved registry, keeping one `.bak` of the previous file.
/// Hand edits are not kept. Never writes a token.
#[tauri::command]
pub fn notifier_config_write(kv: State<'_, KvStore>) -> Result<WriteOutcome, AppError> {
    #[cfg(target_os = "macos")]
    {
        let n = alerts::stored(&kv).map_err(AppError::Alerts)?;
        let text = macos::generate(&n).map_err(AppError::Alerts)?;
        let home = home()?;
        let path = macos::config_path(&home);
        let backed_up = macos::write_config(&path, &text)?;
        let credential = (!n.server.is_empty()).then(|| notifier_has_credential(&n.server));
        Ok(WriteOutcome {
            config_path: path.display().to_string(),
            backed_up,
            status: macos::status(
                &home,
                std::path::Path::new("/Applications"),
                &notifier_running,
                credential,
            ),
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = &kv;
        Err(AppError::Alerts(
            "the notifier config is written on a Mac only".to_string(),
        ))
    }
}
