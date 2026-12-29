//! Command-facing sync DTOs (03-04, D-03). These are the webview-facing shapes the register-once
//! `sync_*` Tauri commands take and return. They are deliberately **secret-free**: no token, no key
//! material, no plaintext path leaves the Rust core through these types (D-05/D-06/D-13). The only
//! secret-bearing value the sync surface may ever return is the passphrase-wrapped
//! [`sync_crypto::RecoveryKit`] from `sync_e2e_enable` (D-08), which is defined in `sync-crypto` and
//! is ciphertext, not a bare secret.
//!
//! Bodies for the commands that produce these land in later plans; this plan fixes the shapes so the
//! privilege boundary is reviewable up front.

use crate::types::FileId;
use serde::{Deserialize, Serialize};

/// Which transport a configured provider uses (D-15). Nothing is hardcoded-endpoint-only: the custom
/// backend is the default provider, git is the alternative.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncProviderKind {
    /// The custom axum backend (E2E path + content encryption, D-06).
    Custom,
    /// A git remote (SYNC-05; plaintext paths in the remote — documented limitation D-11).
    Git,
}

/// Non-secret, webview-facing summary of one configured sync provider. No credential ever appears
/// here — auth material for a provider lives only in the OS keychain (D-13).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncProviderSummary {
    pub id: String,
    pub name: String,
    pub kind: SyncProviderKind,
    /// Display endpoint (e.g. the server base URL or git remote). `None` for a provider whose
    /// endpoint the user has not set yet. Never carries a token — nothing hardcoded-endpoint-only.
    pub endpoint: Option<String>,
    pub is_default: bool,
}

/// Secret-free input for configuring/adding a sync provider (D-15). Credentials are never passed
/// through config: they are entered at the auth boundary and stored in the keychain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncProviderConfig {
    /// `None` when adding a new provider; `Some(id)` when editing an existing one.
    pub id: Option<String>,
    pub name: String,
    pub kind: SyncProviderKind,
    /// Endpoint / git remote URL. Optional so a provider can be created and configured in steps.
    pub endpoint: Option<String>,
    /// Make this the default provider.
    pub make_default: bool,
}

/// Overall sync status for the webview (non-secret: counts + an opaque provider id + ISO timestamps).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStatus {
    pub running: bool,
    /// The active provider id, if any is configured.
    pub provider_id: Option<String>,
    /// Last successful sync, ISO 8601 (`None` if never).
    pub last_sync: Option<String>,
    /// Local changes not yet pushed.
    pub pending: u32,
    /// Unresolved conflict copies on disk (SYNC-02, D-14).
    pub conflicts: u32,
}

/// Result of one sync run (SYNC-01). Counts only — never a path or content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncRunReport {
    pub pushed: u32,
    pub pulled: u32,
    pub conflicts: u32,
    pub deleted: u32,
}

/// Progress events streamed over the `sync_now` [`tauri::ipc::Channel`]. Tagged by `kind`; carries no
/// plaintext content, only opaque file ids, client-side paths for display, and counts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SyncEvent {
    /// A run has started; `total` is the number of changes to process.
    Start { total: u32 },
    /// Incremental progress.
    Progress { done: u32, total: u32 },
    /// A conflict copy was written (SYNC-02, D-14); `path` is the local plaintext path for display.
    Conflict { file_id: FileId, path: String },
    /// The run finished with its report.
    Done { report: SyncRunReport },
}

/// One unresolved conflict copy (SYNC-02, D-14). The path is the local, client-side plaintext path;
/// it never crosses to the server (D-06).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictEntry {
    pub file_id: FileId,
    /// Local plaintext path of the conflict copy, e.g. `Note (conflict <device> <ISO8601>).md`.
    pub path: String,
    /// The device that produced the concurrent edit (a non-secret device id).
    pub device: String,
    /// When the conflict was detected, ISO 8601.
    pub detected_at: String,
}

/// Webview-facing E2E status (D-05/D-07). Booleans only — no key material. Distinct from the
/// authenticated `sync_crypto::E2eState` (which is bound into encrypted meta): this adds the
/// device-local `device_enrolled` view the settings UI needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct E2eStatus {
    /// E2E is enabled for this vault.
    pub enabled: bool,
    /// This device lacks the VDK and is locked out (D-07, no plaintext fallback).
    pub locked: bool,
    /// This device has an enrolled device key (can decrypt without the recovery kit).
    pub device_enrolled: bool,
}
