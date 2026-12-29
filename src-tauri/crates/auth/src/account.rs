//! Built-in account client (AUTH-01, D-09) — the non-OAuth sign-in option.
//!
//! The "built-in local account" is a backend username/password account, argon2id-hashed SERVER-side
//! by the 03-09 sync-server (`POST /v1/accounts`, `POST /v1/sessions`). This client POSTs the
//! credentials over a hardened reqwest 0.13 client (no redirects, rustls/ring, loopback-or-https only)
//! and receives an opaque session token, which is stored ONLY in the OS keychain through
//! [`crate::store::TokenStore`] (keychain-only, chunked, redacted — AUTH-04, D-13). The token is never
//! returned to the webview: these functions return a secret-free [`AuthStatus`].
//!
//! The password reaches this layer as a non-`Serialize` [`SecretString`] and is exposed as plaintext
//! ONLY at the single POST boundary (the server needs it to verify argon2id); it is never logged,
//! stored, or returned.

use std::sync::Arc;

use redact::Registry;
use secrets::{ExposeSecret, SecretStore, SecretString};
use serde::Deserialize;
use serde_json::json;
use url::Url;

use crate::error::AuthError;
use crate::loopback::validate_url;
use crate::store::TokenStore;
use crate::types::{AuthKind, AuthStatus, TokenBundle};

#[derive(Deserialize)]
struct SessionToken {
    token: String,
}

/// Install the ring crypto provider before building a reqwest client (reqwest is `rustls-no-provider`,
/// D-02, so a provider must be set in-process first). Idempotent.
fn ensure_ring() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// The hardened account HTTP client: no redirect following (SSRF), rustls/ring.
fn http_client() -> Result<reqwest::Client, AuthError> {
    ensure_ring();
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| AuthError::DiscoveryFailed)
}

/// Validate the server base URL (https or loopback http) and build `{base}/{path}`.
fn endpoint(server_url: &str, path: &str) -> Result<String, AuthError> {
    let base = Url::parse(server_url).map_err(|_| AuthError::DiscoveryFailed)?;
    validate_url(&base)?;
    Ok(format!("{}/{}", server_url.trim_end_matches('/'), path.trim_start_matches('/')))
}

/// Sign in to the built-in account (AUTH-01): POST the credentials to `POST /v1/sessions`, store the
/// returned opaque token in the keychain under `sync-auth:<username>`, and report a signed-in status.
/// A rejected login (`401`) yields [`AuthError::InvalidCredentials`]; the token never leaves Rust.
pub async fn account_login(
    server_url: &str,
    username: &str,
    password: SecretString,
    store: Arc<dyn SecretStore>,
    registry: Registry,
) -> Result<AuthStatus, AuthError> {
    let url = endpoint(server_url, "v1/sessions")?;
    let client = http_client()?;
    // The password is exposed ONLY here, at the POST boundary, to let the server verify argon2id.
    let body = json!({ "username": username, "password": password.expose_secret() });
    let resp = client.post(url).json(&body).send().await.map_err(|_| AuthError::DiscoveryFailed)?;

    match resp.status().as_u16() {
        200 => {
            let token: SessionToken = resp.json().await.map_err(|_| AuthError::DiscoveryFailed)?;
            let bundle = TokenBundle::new(SecretString::from(token.token), None);
            TokenStore::new(store, registry, username)?.save(&bundle)?;
            Ok(AuthStatus { signed_in: true, kind: AuthKind::Account, subject: Some(username.to_string()) })
        }
        401 => Err(AuthError::InvalidCredentials),
        _ => Err(AuthError::DiscoveryFailed),
    }
}

/// Create a built-in account (AUTH-01, D-09): POST to `POST /v1/accounts`, then sign in so the caller
/// ends up with a keychain-only session token. A duplicate username maps to
/// [`AuthError::InvalidCredentials`] (the account cannot be created under those credentials).
pub async fn account_create(
    server_url: &str,
    username: &str,
    password: SecretString,
    store: Arc<dyn SecretStore>,
    registry: Registry,
) -> Result<AuthStatus, AuthError> {
    let url = endpoint(server_url, "v1/accounts")?;
    let client = http_client()?;
    let body = json!({ "username": username, "password": password.expose_secret() });
    let resp = client.post(url).json(&body).send().await.map_err(|_| AuthError::DiscoveryFailed)?;

    match resp.status().as_u16() {
        201 => account_login(server_url, username, password, store, registry).await,
        // 409 duplicate / other 4xx: cannot establish an account under these credentials.
        400..=499 => Err(AuthError::InvalidCredentials),
        _ => Err(AuthError::DiscoveryFailed),
    }
}

/// Clear the stored session token for `username` (logout). The keychain entry (and any chunks) is
/// removed; nothing is returned.
pub fn logout(store: Arc<dyn SecretStore>, registry: Registry, username: &str) -> Result<(), AuthError> {
    TokenStore::new(store, registry, username)?.clear()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oidc::token_secret_key;
    use axum::routing::post;
    use axum::{Json, Router};
    use secrets::MemoryStore;
    use serde_json::Value;

    /// A tiny stand-in for the 03-09 server: `POST /v1/sessions` returns a token for the fixed
    /// credentials and 401 otherwise; `POST /v1/accounts` returns 201, or 409 for a taken name.
    async fn mock_server() -> String {
        let app = Router::new()
            .route(
                "/v1/sessions",
                post(|Json(body): Json<Value>| async move {
                    let ok = body["username"] == "alice" && body["password"] == "correct horse";
                    if ok {
                        (axum::http::StatusCode::OK, Json(json!({ "token": "opaque-session-token-abcdef" })))
                            .into_response()
                    } else {
                        axum::http::StatusCode::UNAUTHORIZED.into_response()
                    }
                }),
            )
            .route(
                "/v1/accounts",
                post(|Json(body): Json<Value>| async move {
                    if body["username"] == "taken" {
                        axum::http::StatusCode::CONFLICT.into_response()
                    } else {
                        (axum::http::StatusCode::CREATED, Json(json!({ "account_id": "acct-1" })))
                            .into_response()
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}")
    }

    use axum::response::IntoResponse;

    #[tokio::test]
    async fn login_stores_token_in_keychain_and_returns_secret_free_status() {
        let base = mock_server().await;
        let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
        let reg = Registry::new();

        let status = account_login(
            &base,
            "alice",
            SecretString::from("correct horse".to_string()),
            store.clone(),
            reg.clone(),
        )
        .await
        .expect("login succeeds");

        assert!(status.signed_in);
        assert_eq!(status.kind, AuthKind::Account);
        assert_eq!(status.subject.as_deref(), Some("alice"));

        // The opaque token landed in the keychain (chunk header at the base entry), not in the status.
        let key = token_secret_key("alice").unwrap();
        assert!(store.get(&key).unwrap().is_some(), "token must be stored under sync-auth:alice");
        let json = serde_json::to_string(&status).unwrap();
        assert!(!json.contains("opaque-session-token"), "status must not leak the token: {json}");
        // And it is redact-registered.
        assert!(!redact::scrub("x opaque-session-token-abcdef y", &reg).contains("opaque-session-token"));
    }

    #[tokio::test]
    async fn wrong_password_is_invalid_credentials_and_stores_nothing() {
        let base = mock_server().await;
        let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
        let err = account_login(
            &base,
            "alice",
            SecretString::from("wrong".to_string()),
            store.clone(),
            Registry::new(),
        )
        .await
        .expect_err("bad password rejected");
        assert_eq!(err, AuthError::InvalidCredentials);
        assert!(store.get(&token_secret_key("alice").unwrap()).unwrap().is_none(), "no token on failure");
    }

    #[tokio::test]
    async fn create_then_login_round_trips() {
        let base = mock_server().await;
        let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
        let status = account_create(
            &base,
            "alice",
            SecretString::from("correct horse".to_string()),
            store.clone(),
            Registry::new(),
        )
        .await
        .expect("create + login");
        assert!(status.signed_in);
        assert!(store.get(&token_secret_key("alice").unwrap()).unwrap().is_some());
    }

    #[tokio::test]
    async fn duplicate_account_is_invalid_credentials() {
        let base = mock_server().await;
        let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
        let err = account_create(
            &base,
            "taken",
            SecretString::from("whatever-123".to_string()),
            store,
            Registry::new(),
        )
        .await
        .expect_err("duplicate rejected");
        assert_eq!(err, AuthError::InvalidCredentials);
    }

    #[tokio::test]
    async fn logout_clears_the_token() {
        let base = mock_server().await;
        let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
        let reg = Registry::new();
        account_login(&base, "alice", SecretString::from("correct horse".to_string()), store.clone(), reg.clone())
            .await
            .unwrap();
        logout(store.clone(), reg, "alice").unwrap();
        assert!(store.get(&token_secret_key("alice").unwrap()).unwrap().is_none());
    }
}
