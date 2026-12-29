//! Typed events emitted Rust -> webview ("events up"). Only the main window is targeted.

use serde::Serialize;
use std::collections::BTreeMap;
use vault_index::CachedMetadata;
use tauri::{AppHandle, Emitter, Runtime};

pub const UPDATE_PROGRESS: &str = "update:progress";
pub const UPDATE_STATE: &str = "update:state";
pub const VAULT_FILE_CHANGED: &str = "vault:file-changed";
pub const APP_ERROR: &str = "app:error";
pub const INDEX_CHANGED: &str = "index:changed";
pub const INDEX_READY: &str = "index:ready";
pub const BRAIN_HEALTH: &str = "brain:health";
pub const BRAIN_CAPABILITIES_CHANGED: &str = "brain:capabilities-changed";
pub const BRAIN_QUEUE_CHANGED: &str = "brain:queue-changed";
pub const BRAIN_AUTH: &str = "brain:auth";
/// Phase 3 sync (03-16). The full `SyncEvent` stream (start/progress/conflict/done) from the
/// background auto-sync worker; carries only counts, opaque file ids and client-side display paths
/// — never a key, token or blob (D-05/D-06/D-13).
pub const SYNC_EVENT: &str = "sync:event";
/// Phase 3 auth (03-16). OAuth/OIDC sign-in progress; carries only a provider id and a phase word.
pub const AUTH_PHASE: &str = "auth:phase";

#[derive(Debug, Clone, Serialize)]
pub struct UpdateProgress {
    pub chunk: u64,
    pub total: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateState {
    pub state: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    Created,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileChange {
    pub path: String,
    pub kind: ChangeKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// One debounced window of external changes. `overflow` means "re-list the tree".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChangedBatch {
    pub changes: Vec<FileChange>,
    pub overflow: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppErrorEvent {
    pub message: String,
}

#[allow(dead_code)]
pub fn emit_update_progress(app: &AppHandle, p: UpdateProgress) -> tauri::Result<()> {
    app.emit_to("main", UPDATE_PROGRESS, p)
}

#[allow(dead_code)]
pub fn emit_update_state(app: &AppHandle, s: UpdateState) -> tauri::Result<()> {
    app.emit_to("main", UPDATE_STATE, s)
}

#[allow(dead_code)]
pub fn emit_file_changed<R: Runtime>(app: &AppHandle<R>, p: FileChangedBatch) -> tauri::Result<()> {
    app.emit_to("main", VAULT_FILE_CHANGED, p)
}

#[allow(dead_code)]
pub fn emit_app_error(app: &AppHandle, e: AppErrorEvent) -> tauri::Result<()> {
    app.emit_to("main", APP_ERROR, e)
}

/// One indexed file. `cache` is absent for attachments and notes that were not scanned.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IndexFileEntry {
    pub path: String,
    pub mtime: i64,
    pub size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache: Option<CachedMetadata>,
}

pub type CountMap = BTreeMap<String, u32>;

/// Small, seq-numbered index delta. `None` in `resolved`/`unresolved` means the source was removed.
/// Bulk data never travels through events; it goes over the `index_snapshot` channel.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IndexChanged {
    pub seq: u64,
    pub upserts: Vec<IndexFileEntry>,
    pub removes: Vec<String>,
    pub resolved: BTreeMap<String, Option<CountMap>>,
    pub unresolved: BTreeMap<String, Option<CountMap>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct IndexReady {
    pub seq: u64,
}

pub fn emit_index_changed<R: Runtime>(app: &AppHandle<R>, c: IndexChanged) -> tauri::Result<()> {
    app.emit_to("main", INDEX_CHANGED, c)
}

pub fn emit_index_ready<R: Runtime>(app: &AppHandle<R>, r: IndexReady) -> tauri::Result<()> {
    app.emit_to("main", INDEX_READY, r)
}

/// Per-brain health change. Carries only the brain id, a state and a static detail word:
/// never server text, URLs or credentials.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainHealthEvent {
    pub brain_id: String,
    pub state: brain_client::types::Health,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainCapabilitiesChangedEvent {
    pub brain_id: String,
}

pub fn emit_brain_health<R: Runtime>(app: &AppHandle<R>, e: BrainHealthEvent) -> tauri::Result<()> {
    app.emit_to("main", BRAIN_HEALTH, e)
}

pub fn emit_brain_capabilities_changed<R: Runtime>(app: &AppHandle<R>, brain_id: &str) -> tauri::Result<()> {
    app.emit_to("main", BRAIN_CAPABILITIES_CHANGED, BrainCapabilitiesChangedEvent { brain_id: brain_id.to_string() })
}

/// Carries only the brain id; the webview re-lists that brain's queue.
pub fn emit_brain_queue_changed<R: Runtime>(app: &AppHandle<R>, brain_id: &str) -> tauri::Result<()> {
    app.emit_to("main", BRAIN_QUEUE_CHANGED, BrainCapabilitiesChangedEvent { brain_id: brain_id.to_string() })
}

/// OAuth sign-in progress. Carries only the brain id and a phase word (started, waiting, success,
/// failed, cancelled): never a URL, code, state or token.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainAuthEvent {
    pub brain_id: String,
    pub phase: &'static str,
}

pub fn emit_brain_auth<R: Runtime>(app: &AppHandle<R>, brain_id: &str, phase: &'static str) -> tauri::Result<()> {
    app.emit_to("main", BRAIN_AUTH, BrainAuthEvent { brain_id: brain_id.to_string(), phase })
}

/// Background auto-sync progress (03-16). The payload IS the sync-core [`sync_core::SyncEvent`] —
/// a tagged enum of counts, opaque file ids and client-side display paths. It never carries a key,
/// token or note content (D-05/D-06/D-13): `sync_now`'s own `Channel<SyncEvent>` and this app-wide
/// stream share the exact same secret-free shape.
pub fn emit_sync_event<R: Runtime>(app: &AppHandle<R>, event: sync_core::SyncEvent) -> tauri::Result<()> {
    app.emit_to("main", SYNC_EVENT, event)
}

/// OAuth/OIDC sign-in progress (03-16). Carries ONLY a provider id and a phase word (started,
/// waiting, success, failed, cancelled): never a URL, authorization code, state, token or subject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuthPhaseEvent {
    pub provider_id: String,
    pub phase: &'static str,
}

pub fn emit_auth_phase<R: Runtime>(app: &AppHandle<R>, provider_id: &str, phase: &'static str) -> tauri::Result<()> {
    app.emit_to("main", AUTH_PHASE, AuthPhaseEvent { provider_id: provider_id.to_string(), phase })
}
