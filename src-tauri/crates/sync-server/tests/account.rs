//! AUTH-01 — built-in backend account spec, RED-first (plan 03-05, D-09, D-17).
//!
//! The built-in sign-in option is a backend username/password account whose password is argon2id-
//! hashed SERVER-SIDE and never stored in the clear; login issues an OPAQUE (non-JWT) session token;
//! and one user can never read another user's blobs (per-user isolation). This suite pins the HTTP
//! contract the real axum router (03-09) must satisfy:
//!
//!   POST /v1/accounts   {username, password}            -> 201 {account_id}
//!   POST /v1/sessions   {username, password}            -> 200 {token}   | 401 on bad password
//!   PUT  /v1/blobs/{id} (Bearer token) {meta_ct, blob_ct, vv_summary} -> 200
//!   GET  /v1/blobs/{id} (Bearer token)                  -> 200 blob | 403 (not owner) | 404
//!
//! RED now: `InprocServer` serves an empty `axum::Router::new()` until 03-09, so every route 404s and
//! the assertions (each naming 03-09) fail on unimplemented BEHAVIOR, not a compile gap.

mod support;

use support::inproc_server::InprocServer;

fn http() -> reqwest::Client {
    // sync-server's reqwest is built with `rustls-no-provider` (D-02); install the ring provider
    // before the first client is built.
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    reqwest::Client::builder().build().expect("build reqwest client")
}

async fn create_account(c: &reqwest::Client, base: &str, user: &str, pass: &str) -> reqwest::Response {
    c.post(format!("{base}/v1/accounts"))
        .json(&serde_json::json!({ "username": user, "password": pass }))
        .send()
        .await
        .expect("send create-account request")
}

async fn login(c: &reqwest::Client, base: &str, user: &str, pass: &str) -> reqwest::Response {
    c.post(format!("{base}/v1/sessions"))
        .json(&serde_json::json!({ "username": user, "password": pass }))
        .send()
        .await
        .expect("send login request")
}

/// AUTH-01 (03-09): create an account, then login. The right password issues a token; the wrong
/// password is rejected with no token. The server stores an argon2id hash, never the password.
#[tokio::test]
async fn account_create_then_login() {
    let server = InprocServer::start().await;
    let c = http();
    let base = server.base_url();

    let created = create_account(&c, &base, "ada", "s3cret-passphrase-xyz").await;
    assert_eq!(created.status().as_u16(), 201, "03-09: POST /v1/accounts must create the account");

    // Correct password -> a token.
    let ok = login(&c, &base, "ada", "s3cret-passphrase-xyz").await;
    assert_eq!(ok.status().as_u16(), 200, "03-09: login with the right password must succeed");
    let body: serde_json::Value = ok.json().await.expect("03-09: login returns a JSON token");
    let token = body["token"].as_str().expect("03-09: login response carries a token");
    assert!(!token.is_empty(), "03-09: issued token must be non-empty");

    // Wrong password -> 401, no token.
    let bad = login(&c, &base, "ada", "wrong-password").await;
    assert_eq!(bad.status().as_u16(), 401, "03-09: wrong password must be rejected");
    let bad_body: serde_json::Value = bad.json().await.unwrap_or(serde_json::json!({}));
    assert!(bad_body.get("token").is_none(), "03-09: a rejected login must not return a token");

    server.shutdown();
}

/// AUTH-01 (03-09, D-09): the issued session token is OPAQUE — not a `.`-delimited JWT. The server
/// holds opaque, revocable tokens; nothing JWT-shaped leaks account claims to the client.
#[tokio::test]
async fn token_is_opaque_not_jwt() {
    let server = InprocServer::start().await;
    let c = http();
    let base = server.base_url();

    create_account(&c, &base, "grace", "another-passphrase-123").await;
    let resp = login(&c, &base, "grace", "another-passphrase-123").await;
    assert_eq!(resp.status().as_u16(), 200, "03-09: login must succeed before inspecting the token");
    let body: serde_json::Value = resp.json().await.expect("03-09: token JSON");
    let token = body["token"].as_str().expect("03-09: token present");
    assert_ne!(
        token.split('.').count(),
        3,
        "03-09: the token must be opaque, NOT a 3-part JWT ({token})",
    );

    server.shutdown();
}

/// AUTH-01 (03-09): per-user isolation — user A's token cannot read user B's blob (403). The store is
/// keyed by owner; a valid token for one account grants no access to another's objects.
#[tokio::test]
async fn per_user_isolation() {
    let server = InprocServer::start().await;
    let c = http();
    let base = server.base_url();

    create_account(&c, &base, "alice", "alice-passphrase-aaa").await;
    create_account(&c, &base, "bob", "bob-passphrase-bbb").await;

    let a_token = login(&c, &base, "alice", "alice-passphrase-aaa")
        .await
        .json::<serde_json::Value>()
        .await
        .ok()
        .and_then(|v| v["token"].as_str().map(str::to_owned))
        .expect("03-09: alice must receive a token");
    let b_token = login(&c, &base, "bob", "bob-passphrase-bbb")
        .await
        .json::<serde_json::Value>()
        .await
        .ok()
        .and_then(|v| v["token"].as_str().map(str::to_owned))
        .expect("03-09: bob must receive a token");

    // Alice stores a blob (ciphertext under E2E, D-06).
    let file_id = "alice-file-0001";
    let put = c
        .put(format!("{base}/v1/blobs/{file_id}"))
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {a_token}"))
        .json(&serde_json::json!({ "meta_ct": [1, 2, 3], "blob_ct": [4, 5, 6], "vv_summary": [] }))
        .send()
        .await
        .expect("send put-blob");
    assert_eq!(put.status().as_u16(), 200, "03-09: alice must be able to store her own blob");

    // Bob's valid token must NOT read Alice's blob.
    let bob_read = c
        .get(format!("{base}/v1/blobs/{file_id}"))
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {b_token}"))
        .send()
        .await
        .expect("send get-blob");
    assert_eq!(
        bob_read.status().as_u16(),
        403,
        "03-09: user B must be forbidden from reading user A's blob (per-user isolation)",
    );

    server.shutdown();
}
