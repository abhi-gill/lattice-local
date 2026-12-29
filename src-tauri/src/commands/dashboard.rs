//! The Brains dashboard commands (LCC-30, option A1). Thin wrappers over `cc_session::DashboardService`, which holds the logic and the
//! tests (they run without a webview).
//!
//! The control-center password is typed in Lattice and goes into the OS keychain only: `dashboard_password_set` writes it and
//! `dashboard_password_clear` removes it; there is no command that returns it, and `dashboard_status` reports a boolean. The login cookie
//! lives in the Rust process's memory and is never returned. Every failure is a fixed `[dashboard/<code>]` reason (never the server's
//! text or a secret). Reads are GETs only (`brain-client`'s control-center client). No command name contains "token".

use crate::brain_state::BrainManager;
use crate::error::AppError;
use crate::state::SecretsState;
use brain_client::cc_client::ListPage;
use brain_client::dash::Point;
use brain_client::dash_sync::DashboardSnapshot;
use brain_client::netpolicy::{endpoint_fingerprint, store_endpoint};
use brain_client::BrainId;
use cc_session::service::{BrainCtx, DashboardService, DashboardStatus};
use secrets::SecretString;
use tauri::State;

/// The brain's id, MCP-endpoint fingerprint and private-network opt-in, from its configuration.
fn ctx(brains: &BrainManager, brain_id: &str) -> Result<BrainCtx, AppError> {
    let id = BrainId::parse(brain_id)?;
    let cfg = brains.get(&id)?;
    let url = store_endpoint(&cfg.endpoint, cfg.allow_private_network)?;
    Ok(BrainCtx { id, endpoint_fp: endpoint_fingerprint(&url), allow_private: cfg.allow_private_network })
}

/// Whether the brain has a control center, whether a password is saved (a boolean) and whether a session is open.
#[tauri::command]
pub fn dashboard_status(
    brain_id: String,
    brains: State<'_, BrainManager>,
    svc: State<'_, DashboardService>,
) -> Result<DashboardStatus, AppError> {
    Ok(svc.status(&ctx(&brains, &brain_id)?))
}

/// Set (or, with an empty string, remove) the brain's control-center URL: https, an origin only, validated.
#[tauri::command]
pub fn dashboard_url_set(
    brain_id: String,
    url: String,
    brains: State<'_, BrainManager>,
    svc: State<'_, DashboardService>,
) -> Result<DashboardStatus, AppError> {
    Ok(svc.set_url(&ctx(&brains, &brain_id)?, &url)?)
}

/// Write-only: the password goes to the keychain and is never returned or echoed. It is registered for log redaction first.
#[tauri::command]
pub fn dashboard_password_set(
    brain_id: String,
    value: String,
    brains: State<'_, BrainManager>,
    svc: State<'_, DashboardService>,
    secrets: State<'_, SecretsState>,
) -> Result<DashboardStatus, AppError> {
    let c = ctx(&brains, &brain_id)?;
    if !value.is_empty() {
        secrets.registry.register(&value);
    }
    Ok(svc.set_password(&c, SecretString::from(value))?)
}

#[tauri::command]
pub fn dashboard_password_clear(
    brain_id: String,
    brains: State<'_, BrainManager>,
    svc: State<'_, DashboardService>,
) -> Result<DashboardStatus, AppError> {
    Ok(svc.clear_password(&ctx(&brains, &brain_id)?)?)
}

/// The cached dashboard: every section with its last good value and age. No network.
#[tauri::command]
pub fn dashboard_get(
    brain_id: String,
    brains: State<'_, BrainManager>,
    svc: State<'_, DashboardService>,
) -> Result<DashboardSnapshot, AppError> {
    Ok(svc.snapshot(&ctx(&brains, &brain_id)?)?)
}

/// Read the control center (logging in if needed) and update the cache. Fails with a reason code when logins are stopped or nothing
/// could be read; the cache keeps its last good values either way.
#[tauri::command]
pub async fn dashboard_refresh(
    brain_id: String,
    brains: State<'_, BrainManager>,
    svc: State<'_, DashboardService>,
) -> Result<DashboardSnapshot, AppError> {
    let c = ctx(&brains, &brain_id)?;
    Ok(svc.refresh(&c).await?)
}

/// A cached series (`health.<column>`) over 7, 28 or 90 days. No network.
#[tauri::command]
pub fn dashboard_history(
    brain_id: String,
    metric: String,
    days: u32,
    brains: State<'_, BrainManager>,
    svc: State<'_, DashboardService>,
) -> Result<Vec<Point>, AppError> {
    Ok(svc.history(&ctx(&brains, &brain_id)?, &metric, days)?)
}

/// One page (50 rows) of pages, links, timeline, tags, facts or fact_entities, read live. Lists are not cached.
#[tauri::command]
pub async fn dashboard_list(
    brain_id: String,
    kind: String,
    offset: u64,
    brains: State<'_, BrainManager>,
    svc: State<'_, DashboardService>,
) -> Result<ListPage, AppError> {
    let c = ctx(&brains, &brain_id)?;
    Ok(svc.list(&c, &kind, offset).await?)
}
