//! The axum sync backend (D-15, in-repo; deploy owner-gated). A dumb, per-user ciphertext blob
//! store: it stores objects by opaque `file_id`, enforces per-user isolation via a bearer-token
//! auth extractor on every data route, and stays blind to plaintext. The server never reconciles
//! versions; all client-side path/lookup/reconciliation logic lives off-server (D-06). A
//! `tower-http` body-size limit guards every route (offline brute-force / oversize mitigation,
//! T-03-09-3).
//!
//! HTTP contract (pinned by the 03-05 RED `tests/account.rs`):
//!   POST   /v1/accounts            {username, password}                 -> 201 {account_id}
//!   POST   /v1/sessions            {username, password}                 -> 200 {token} | 401
//!   GET    /v1/changes?since=<seq> (Bearer)                             -> 200 [{file_id,...}]
//!   PUT    /v1/blobs/{file_id}     (Bearer) {meta_ct, blob_ct, vv_summary} -> 200 | 403
//!   GET    /v1/blobs/{file_id}     (Bearer)                             -> 200 {meta_ct,blob_ct} | 403 | 404
//!   DELETE /v1/blobs/{file_id}     (Bearer)                             -> 200 | 403 | 404

use std::sync::Arc;

use axum::extract::{FromRequestParts, Path, State};
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::http::{StatusCode, Uri};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tower_http::limit::RequestBodyLimitLayer;

use crate::accounts;
use crate::store::Store;

/// Max accepted request body. Ciphertext blobs are bounded well under this; it caps abuse and
/// keeps `/v1/sessions` cheap to reject (T-03-09-3).
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;

/// Build the backend router bound to `store` as shared state (D-15).
pub fn build(store: Arc<Store>) -> Router {
    Router::new()
        .route("/v1/accounts", post(create_account))
        .route("/v1/sessions", post(create_session))
        .route("/v1/changes", get(list_changes))
        .route(
            "/v1/blobs/{file_id}",
            get(get_blob).put(put_blob).delete(delete_blob),
        )
        .layer(RequestBodyLimitLayer::new(MAX_BODY_BYTES))
        .with_state(store)
}

// ---- auth extractor: gates every data route per user (key_link: Authorization) --------------

/// An authenticated user, identified from `Authorization: Bearer <opaque-token>`. Its presence as a
/// handler argument is what enforces per-user isolation: no valid token -> 401, and every query is
/// scoped to `user_id`.
struct AuthUser {
    user_id: String,
}

impl FromRequestParts<Arc<Store>> for AuthUser {
    type Rejection = StatusCode;

    async fn from_request_parts(
        parts: &mut Parts,
        store: &Arc<Store>,
    ) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .ok_or(StatusCode::UNAUTHORIZED)?;

        let user_id = accounts::verify_token(store, token)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .ok_or(StatusCode::UNAUTHORIZED)?;

        Ok(AuthUser { user_id })
    }
}

// ---- payloads --------------------------------------------------------------------------------

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
}

#[derive(Serialize)]
struct AccountCreated {
    account_id: String,
}

#[derive(Serialize)]
struct SessionToken {
    token: String,
}

#[derive(Deserialize)]
struct BlobUpload {
    meta_ct: Vec<u8>,
    blob_ct: Vec<u8>,
    #[serde(default)]
    vv_summary: Vec<u8>,
}

#[derive(Serialize)]
struct BlobBody {
    meta_ct: Vec<u8>,
    blob_ct: Vec<u8>,
}

// ---- handlers --------------------------------------------------------------------------------

async fn create_account(
    State(store): State<Arc<Store>>,
    Json(req): Json<Credentials>,
) -> impl IntoResponse {
    match accounts::create_account(&store, &req.username, &req.password) {
        Ok(acct) => (StatusCode::CREATED, Json(AccountCreated { account_id: acct.id })).into_response(),
        Err(accounts::AccountError::DuplicateUser) => StatusCode::CONFLICT.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn create_session(
    State(store): State<Arc<Store>>,
    Json(req): Json<Credentials>,
) -> impl IntoResponse {
    match accounts::verify_login(&store, &req.username, &req.password) {
        Ok(Some(token)) => (StatusCode::OK, Json(SessionToken { token: token.0 })).into_response(),
        Ok(None) => StatusCode::UNAUTHORIZED.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn put_blob(
    auth: AuthUser,
    State(store): State<Arc<Store>>,
    Path(file_id): Path<String>,
    Json(req): Json<BlobUpload>,
) -> impl IntoResponse {
    // Owner scoping: a pre-existing object owned by someone else is forbidden to overwrite.
    match store.blob_owner(&file_id) {
        Ok(Some(owner)) if owner != auth.user_id => return StatusCode::FORBIDDEN,
        Ok(_) => {}
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR,
    }
    match store.put_blob(&file_id, &auth.user_id, &req.meta_ct, &req.blob_ct, &req.vv_summary) {
        Ok(()) => StatusCode::OK,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

async fn get_blob(
    auth: AuthUser,
    State(store): State<Arc<Store>>,
    Path(file_id): Path<String>,
) -> impl IntoResponse {
    match store.get_blob(&file_id) {
        Ok(Some((owner, _, _, _))) if owner != auth.user_id => StatusCode::FORBIDDEN.into_response(),
        Ok(Some((_, _, _, true))) => StatusCode::NOT_FOUND.into_response(),
        Ok(Some((_, meta_ct, blob_ct, false))) => {
            (StatusCode::OK, Json(BlobBody { meta_ct, blob_ct })).into_response()
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn delete_blob(
    auth: AuthUser,
    State(store): State<Arc<Store>>,
    Path(file_id): Path<String>,
) -> impl IntoResponse {
    match store.blob_owner(&file_id) {
        Ok(Some(owner)) if owner != auth.user_id => StatusCode::FORBIDDEN,
        Ok(Some(_)) => match store.delete_blob(&file_id) {
            Ok(()) => StatusCode::OK,
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
        },
        Ok(None) => StatusCode::NOT_FOUND,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

async fn list_changes(
    auth: AuthUser,
    State(store): State<Arc<Store>>,
    uri: Uri,
) -> impl IntoResponse {
    let since = uri
        .query()
        .and_then(|q| {
            q.split('&')
                .find_map(|kv| kv.strip_prefix("since="))
                .and_then(|v| v.parse::<i64>().ok())
        })
        .unwrap_or(0);

    match store.list_changes(&auth.user_id, since) {
        Ok(changes) => (StatusCode::OK, Json(changes)).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
