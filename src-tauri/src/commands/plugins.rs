//! Plugin broker IPC surface (Phase 5, D-04 register-once; D-05 token-only identity).
//!
//! The entire `plugin_*` broker surface is registered ONCE here as typed RED stubs. Every stub
//! returns `PluginError::NotImplemented`; later plans (05-05 onward) fill the bodies by delegating
//! to the `plugin-host` crate — they NEVER edit `commands.list`, `generate_handler!`,
//! `capabilities/main.json`, the isolation ALLOWED list, `src/ipc/plugins.ts` or the mocks again.
//!
//! The four broker commands (`plugin_fs`/`plugin_data`/`plugin_exec`/`plugin_http`) take a
//! Rust-minted per-activation `token` and NEVER a JS-supplied plugin id — the token is the identity
//! (D-05). No command name contains a secret-shaped substring.

use crate::error::AppError;
use crate::kv::KvStore;
use crate::plugin_state::PluginHost;
use crate::state::{SecretsState, VaultState, WriteLogState};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::State;

/// Typed, non-leaking plugin error. Display is `[plugin/<code>] ...` (mirrors `BrainError`), so the
/// webview sees a stable machine code and never a leaked internal detail.
#[derive(Debug, thiserror::Error)]
#[allow(dead_code)] // Variants beyond NotImplemented are constructed by later broker plans.
pub enum PluginError {
    #[error("[plugin/not_implemented] {0}")]
    NotImplemented(&'static str),
    #[error("[plugin/denied] not allowed")]
    Denied,
    #[error("[plugin/unknown_plugin] no such plugin")]
    UnknownPlugin,
    #[error("[plugin/invalid] {0}")]
    Invalid(&'static str),
}

impl PluginError {
    /// The `<code>` inside the `[plugin/<code>]` Display prefix.
    pub fn code(&self) -> &'static str {
        match self {
            PluginError::NotImplemented(_) => "not_implemented",
            PluginError::Denied => "denied",
            PluginError::UnknownPlugin => "unknown_plugin",
            PluginError::Invalid(_) => "invalid",
        }
    }
}

/// Map the privileged `plugin-host` crate error onto the app error without leaking detail. The crate
/// owns integrity/identity/authorization; the webview only ever sees the stable `[plugin/<code>]`.
impl From<plugin_host::PluginError> for AppError {
    fn from(e: plugin_host::PluginError) -> Self {
        use plugin_host::PluginError as P;
        AppError::Plugin(match e {
            P::NotImplemented(s) => PluginError::NotImplemented(s),
            P::Denied => PluginError::Denied,
            P::UnknownPlugin => PluginError::UnknownPlugin,
            P::Invalid(s) => PluginError::Invalid(s),
            P::HashMismatch => PluginError::Invalid("hash mismatch"),
            P::Io(_) => PluginError::Invalid("io"),
        })
    }
}

// ---- Typed DTOs (the broker bodies land in 05-05+; these are the wire types). camelCase on the
// wire to match the TS wrappers in src/ipc/plugins.ts. ----

/// One curated plugin and its install/activation state (D-12 curated set).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSummary {
    pub id: String,
    pub name: String,
    pub version: String,
    pub installed: bool,
    pub active: bool,
    /// Honest per-plugin compatibility status (works / partial / unsupported).
    pub compat: String,
}

/// A plugin's grant table: deny beats allow, unknown resource denies (D-05). Resource strings are
/// opaque here (`fs.vault`, `fs.adapter`, `net.hosts`, `exec.git`, ...); the evaluator lives in Rust.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Grants {
    pub allow: Vec<String>,
    pub deny: Vec<String>,
}

/// Result of `plugin_activate`: the per-activation token (minted in Rust), the evaluated grants and
/// the plugin's own base path. The token is never persisted and never logged (D-05).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Activation {
    pub token: String,
    pub grants: Grants,
    pub base_path: String,
}

/// Brokered filesystem operation (multiplexed; the broker reuses `vault-fs` hardening, D-07).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum FsOp {
    Read { path: String },
    Write { path: String, contents: String },
    List { path: String },
    Exists { path: String },
    Mkdir { path: String },
    Remove { path: String },
    Rename { from: String, to: String },
}

/// Result of a `plugin_fs` operation; only the field relevant to the op is populated.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FsOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contents: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entries: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exists: Option<bool>,
}

/// Brokered plugin-data operation against `<vault>/.obsidian/plugins/<id>/data.json` (D-09).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum DataOp {
    Get,
    Save { data: serde_json::Value },
}

/// Result of a `plugin_data` operation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataOut {
    pub data: serde_json::Value,
}

/// Brokered process operation (reuses the Phase-4 `stdio_command` pattern + native confirm, D-07/D-08).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum ExecOp {
    Spawn { program: String, args: Vec<String> },
    Git { args: Vec<String> },
    Kill { child: u64 },
}

/// Streamed `plugin_exec` event (stdout/stderr lines then exit), carried over a Channel.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExecEvent {
    Stdout { child: u64, line: String },
    Stderr { child: u64, line: String },
    Exit { child: u64, code: Option<i32> },
}

/// Brokered HTTP request (reuses `brain-client::netpolicy` SSRF/DNS pinning + host allow-list, D-07).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpReq {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body: Option<String>,
}

/// Brokered HTTP response returned to the plugin.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpResp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

// ---- The ten commands (D-04). Thin delegations only: list/install/activate/deactivate drive the
// app `PluginHost` (05-05); the other six delegate to their `plugin-host` crate module, which
// returns NotImplemented until its owning broker/kill plan fills it (05-06..05-09, 05-19). Because
// the body is a thin delegation, crate `lib.rs` and the register-once surface never change again. ----

#[tauri::command]
pub async fn plugin_list(
    host: State<'_, PluginHost>,
    kv: State<'_, KvStore>,
) -> Result<Vec<PluginSummary>, AppError> {
    Ok(host.list(&kv))
}

#[tauri::command]
pub async fn plugin_install(
    id: String,
    host: State<'_, PluginHost>,
    kv: State<'_, KvStore>,
    vault: State<'_, VaultState>,
) -> Result<PluginSummary, AppError> {
    let root = vault.get()?;
    host.install(&kv, &root, &id)
}

#[tauri::command]
pub async fn plugin_activate(
    id: String,
    host: State<'_, PluginHost>,
    kv: State<'_, KvStore>,
    vault: State<'_, VaultState>,
) -> Result<Activation, AppError> {
    let root = vault.get()?;
    host.activate(&kv, &root, &id)
}

/// Kill-switch (PLGN-07, 05-19). Delegates to `PluginHost::deactivate`, which persists
/// `disabled:true` FIRST (crash-durable boot gate), then revokes the activation token (every
/// subsequent brokered call denies, D-05) and kills tracked git children (05-09). Idempotent: a
/// repeat call is a success no-op, so the webview may fire it freely from the kill UI.
#[tauri::command]
pub async fn plugin_deactivate(
    id: String,
    host: State<'_, PluginHost>,
    kv: State<'_, KvStore>,
) -> Result<(), AppError> {
    host.deactivate(&kv, &id)
}

/// Return the plugin's current persisted grants, or its declared manifest minimum for a fresh
/// install (D-06). Reads app-data only (Rust-side); `id` is a curated, non-secret plugin id — the
/// elevation GATE (not this read) is what D-05/D-06 protect, via the native confirmer in `_set`.
#[tauri::command]
pub async fn plugin_grants_get(
    id: String,
    host: State<'_, PluginHost>,
    kv: State<'_, KvStore>,
) -> Result<Grants, AppError> {
    host.get_grants(&kv, &id)
}

/// Native-confirmed grant elevation (D-06; 04-24 "Run local program?" precedent). The webview may
/// REQUEST a grant change, but only a NATIVE confirmation can widen the set. `confirmed` is the
/// webview's (untrusted, D-01) intent: when false we refuse any widening outright; when true the
/// native dialog is still the authority. Narrowing/revoking never prompts. A declined widening
/// returns `[plugin/denied]` and persists nothing — the webview can never silently self-grant.
#[tauri::command]
pub async fn plugin_grants_set(
    id: String,
    grants: Grants,
    confirmed: bool,
    host: State<'_, PluginHost>,
    kv: State<'_, KvStore>,
    confirmer: State<'_, crate::plugin_state::PluginConfirmer>,
) -> Result<Grants, AppError> {
    // Select the confirmer the host consults on a widening delta: the real native dialog only when
    // the webview claims the user consented; otherwise a fixed `false` that refuses any elevation.
    // Either way the native dialog remains the sole authority for actually widening (T-05-06-1).
    if confirmed {
        host.set_grants(&kv, confirmer.0.as_ref(), &id, grants)
    } else {
        host.set_grants(&kv, &plugin_host::confirm::AutoConfirm(false), &id, grants)
    }
}

/// Broker — identity is `token` (D-05), never a JS plugin id. Delegates to `plugin_host::fs` (05-07).
/// The `vault`/`write_log` State are injected by Tauri (not JS-supplied) so note writes reuse the
/// hardened vault-fs atomic+WriteLog path (D-07, Pitfall 7).
#[tauri::command]
pub async fn plugin_fs(
    token: String,
    op: FsOp,
    host: State<'_, PluginHost>,
    vault: State<'_, VaultState>,
    write_log: State<'_, WriteLogState>,
) -> Result<FsOut, AppError> {
    let root = vault.get()?;
    let op = serde_json::to_value(&op).map_err(|_| PluginError::Invalid("op"))?;
    let out = plugin_host::fs::handle(&host.table, &token, &op, &root, &write_log.0)?;
    serde_json::from_value(out).map_err(|_| AppError::Plugin(PluginError::Invalid("decode")))
}

/// Broker — identity is `token` (D-05), never a JS plugin id. Delegates to `plugin_host::data` (05-07).
/// The `vault`/`secrets` State are injected by Tauri so `data.json` is path-locked to the token's own
/// dir and secret-shaped keys are routed to the OS keychain, never echoed (D-09, Pitfall 5).
#[tauri::command]
pub async fn plugin_data(
    token: String,
    op: DataOp,
    host: State<'_, PluginHost>,
    vault: State<'_, VaultState>,
    secrets: State<'_, SecretsState>,
) -> Result<DataOut, AppError> {
    let root = vault.get()?;
    let op = serde_json::to_value(&op).map_err(|_| PluginError::Invalid("op"))?;
    let out = plugin_host::data::handle(&host.table, &token, &op, &root, secrets.store.as_ref())?;
    serde_json::from_value(out).map_err(|_| AppError::Plugin(PluginError::Invalid("decode")))
}

/// Broker — identity is `token` (D-05), never a JS plugin id. The highest-privilege broker (D-08):
/// spawns ONLY the allow-listed `git`, screens argv/env, native-confirms a configured git path, and
/// streams stdout/stderr over the `Channel` while tracking the child per token for kill-on-deactivate.
///
/// Injected (not JS-supplied): `vault` fixes the cwd to the vault root; `confirmer` is the native
/// OK/Cancel dialog reused for a first-use git-path prompt; the child tracker lives in `host`.
/// `git_override` is `None` for now (no configured-git-path setting is plumbed yet) → the trusted
/// system git is used and no prompt fires; a future setting passes a path here to arm confirmation.
#[tauri::command]
pub async fn plugin_exec(
    token: String,
    op: ExecOp,
    on_event: Channel<ExecEvent>,
    host: State<'_, PluginHost>,
    vault: State<'_, VaultState>,
    confirmer: State<'_, crate::plugin_state::PluginConfirmer>,
) -> Result<u64, AppError> {
    let root = vault.get()?;
    let op = serde_json::to_value(&op).map_err(|_| PluginError::Invalid("op"))?;
    // Forward the crate's tauri-free events onto the Channel the webview is listening on.
    let emit: plugin_host::exec::Emit = std::sync::Arc::new(move |e| {
        use plugin_host::exec::ExecEvent as H;
        let wire = match e {
            H::Stdout { child, line } => ExecEvent::Stdout { child, line },
            H::Stderr { child, line } => ExecEvent::Stderr { child, line },
            H::Exit { child, code } => ExecEvent::Exit { child, code },
        };
        let _ = on_event.send(wire);
    });
    let child = plugin_host::exec::handle(
        &host.table,
        &token,
        &op,
        root.path(),
        confirmer.0.as_ref(),
        None,
        host.children.clone(),
        emit,
    )
    .await?;
    Ok(child)
}

/// Broker — identity is `token` (D-05), never a JS plugin id. Delegates to `plugin_host::http` (05-08).
#[tauri::command]
pub async fn plugin_http(token: String, req: HttpReq, host: State<'_, PluginHost>) -> Result<HttpResp, AppError> {
    let req = serde_json::to_value(&req).map_err(|_| PluginError::Invalid("req"))?;
    let out = plugin_host::http::handle(&host.table, &token, &req).await?;
    serde_json::from_value(out).map_err(|_| AppError::Plugin(PluginError::Invalid("decode")))
}
