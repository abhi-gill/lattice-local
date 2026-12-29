//! Auth command surface (Phase 3, D-09/D-10/D-13): the 9 `auth_*` commands. 03-04 registered them
//! once as typed stubs; 03-16 fills the BODIES only — never commands.list, capabilities, the
//! isolation ALLOWED list, or generate_handler! (the privilege boundary is fixed, D-03).
//!
//! Secret posture (D-13, AUTH-04): tokens live ONLY in the OS keychain — no command returns a
//! `TokenBundle` or any token/secret. Credentials cross as PARAMS (`password`), never as a command
//! name. The webview-facing `password` param is a `String` because `secrets::SecretString` has no
//! serde impl by design; the body wraps it into a `SecretString` immediately and only ever POSTs it
//! for argon2id verify — it is never stored client-side, logged, or returned. Every command
//! delegates to the managed [`AuthManager`]; OAuth progress is reported as `auth:phase` events.

use crate::auth_state::AuthManager;
use crate::error::AppError;
use crate::kv::KvStore;
use crate::state::SecretsState;
use auth::{AuthPresetSummary, AuthProviderSummary, AuthStatus, IssuerConfig};
use secrets::SecretString;
use tauri::{AppHandle, Runtime, State};

#[tauri::command]
pub async fn auth_status(auth: State<'_, AuthManager>, secrets: State<'_, SecretsState>) -> Result<AuthStatus, AppError> {
    Ok(auth.status(&secrets))
}

/// Creates a built-in account against the custom backend (D-09). `password` is a param, never a
/// command name; the body wraps it into a `SecretString` and POSTs it for argon2id hashing server-side.
#[tauri::command]
pub async fn auth_account_create(
    server_url: String,
    username: String,
    password: String,
    auth: State<'_, AuthManager>,
    secrets: State<'_, SecretsState>,
    kv: State<'_, KvStore>,
) -> Result<AuthStatus, AppError> {
    auth.account_create(&kv, &secrets, &server_url, &username, SecretString::from(password)).await
}

/// Signs in to a built-in account (D-09). `password` is a param (see module note); never stored.
#[tauri::command]
pub async fn auth_account_login(
    server_url: String,
    username: String,
    password: String,
    auth: State<'_, AuthManager>,
    secrets: State<'_, SecretsState>,
    kv: State<'_, KvStore>,
) -> Result<AuthStatus, AppError> {
    auth.account_login(&kv, &secrets, &server_url, &username, SecretString::from(password)).await
}

#[tauri::command]
pub async fn auth_logout(
    auth: State<'_, AuthManager>,
    secrets: State<'_, SecretsState>,
    kv: State<'_, KvStore>,
) -> Result<(), AppError> {
    auth.logout(&kv, &secrets)
}

#[tauri::command]
pub async fn auth_preset_list(auth: State<'_, AuthManager>) -> Result<Vec<AuthPresetSummary>, AppError> {
    Ok(auth.preset_list())
}

/// Adds/edits a custom OIDC issuer (AUTH-03) or an edited preset (D-10). `IssuerConfig` is
/// secret-free: issuer URL + BYO public `client_id` + scopes — no client secret (public PKCE client).
#[tauri::command]
pub async fn auth_provider_set(
    config: IssuerConfig,
    auth: State<'_, AuthManager>,
    kv: State<'_, KvStore>,
) -> Result<AuthProviderSummary, AppError> {
    auth.provider_set(&kv, config)
}

#[tauri::command]
pub async fn auth_provider_remove(
    provider_id: String,
    auth: State<'_, AuthManager>,
    kv: State<'_, KvStore>,
) -> Result<(), AppError> {
    auth.provider_remove(&kv, &provider_id)
}

/// Starts the OAuth 2.1 / OIDC PKCE loopback sign-in in the system browser (D-10). Progress and the
/// result go Rust-side (keychain); nothing token-shaped crosses back to the webview.
#[tauri::command]
pub async fn auth_oauth_begin<R: Runtime>(
    provider_id: String,
    app: AppHandle<R>,
    auth: State<'_, AuthManager>,
    secrets: State<'_, SecretsState>,
) -> Result<(), AppError> {
    auth.oauth_begin(&app, &secrets, &provider_id).await
}

#[tauri::command]
pub async fn auth_oauth_cancel<R: Runtime>(app: AppHandle<R>, auth: State<'_, AuthManager>) -> Result<(), AppError> {
    auth.oauth_cancel(&app)
}
