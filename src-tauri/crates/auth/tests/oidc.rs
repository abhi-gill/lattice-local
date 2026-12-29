//! AUTH-02 / AUTH-03 — OIDC discovery + PKCE loopback sign-in spec, RED-first (plan 03-05, D-10,
//! 03-RESEARCH Pattern 7, D-17).
//!
//! Drives the loopback flow against the `MockIssuer` fixture (offline, local port): the auth crate
//! discovers endpoints from the issuer URL, binds a loopback redirect, and builds a PKCE S256
//! authorization URL; a plain reqwest client plays the browser (follows the mock `/authorize` 302 and
//! delivers the callback to the loopback listener); the flow validates `state` + the RFC 9207 `iss`,
//! exchanges the code, validates the id_token, and stores the bundle in the keychain — NEVER
//! returning it (D-13, AUTH-04).
//!
//! RED: `OidcFlow::begin` / `begin_oauth2` / `wait` are `unimplemented!()` until 03-12, so the suite
//! fails naming that plan. The mock issuer + reqwest driving code are real, so these run green the
//! moment 03-12 lands.

mod support;

use std::sync::Arc;

use auth::types::{AuthKind, IssuerConfig};
use auth::{token_secret_key, AuthError, OidcFlow};
use redact::Registry;
use secrets::{MemoryStore, SecretStore};
use support::mock_issuer::MockIssuer;

fn http() -> reqwest::Client {
    support::install_ring();
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("build reqwest client")
}

/// Percent-encode a value (unreserved set per RFC 3986).
fn enc(s: &str) -> String {
    s.bytes()
        .map(|c| match c {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (c as char).to_string(),
            _ => format!("%{c:02X}"),
        })
        .collect()
}

fn oidc_config(issuer: &MockIssuer) -> IssuerConfig {
    IssuerConfig {
        issuer_url: issuer.issuer_url(),
        client_id: issuer.client_id(),
        scopes: vec!["openid".into(), "email".into(), "profile".into()],
    }
}

/// Play the browser: GET the authorization URL (mock returns a 302 to the loopback callback) and
/// deliver that callback to the flow's loopback listener. Returns the 302 `Location`.
async fn drive_browser(c: &reqwest::Client, authorize_url: &str) -> String {
    let resp = c.get(authorize_url).send().await.expect("GET authorize");
    assert_eq!(resp.status().as_u16(), 302, "03-12: mock /authorize must 302 to the loopback");
    let loc = resp.headers().get("location").expect("location header").to_str().unwrap().to_string();
    c.get(&loc).send().await.expect("deliver callback to loopback");
    loc
}

/// AUTH-02 (03-12): full OIDC — discovery populates endpoints from the issuer URL, PKCE S256 is used,
/// `state` + RFC 9207 `iss` are validated, and the id_token validates. Success yields a signed-in
/// OIDC status with the issuer's subject.
#[tokio::test]
async fn oidc_discovery_pkce() {
    let issuer = MockIssuer::start().await;
    let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
    let registry = Registry::new();
    let c = http();

    let flow = OidcFlow::begin(&oidc_config(&issuer), store.clone(), registry, "mock-user")
        .await
        .expect("03-12: begin OIDC flow"); // RED here until 03-12

    drive_browser(&c, flow.authorize_url()).await;
    let status = flow.wait().await.expect("03-12: OIDC sign-in completes");

    assert!(status.signed_in, "03-12: must be signed in after a valid OIDC flow");
    assert_eq!(status.kind, AuthKind::Oidc, "03-12: OIDC flow yields an Oidc status");
    assert_eq!(
        status.subject.as_deref(),
        Some("mock-subject-1234"),
        "03-12: subject must come from the validated id_token",
    );
}

/// AUTH-03 (03-12): a fully custom issuer added via settings — only {issuer_url, client_id, scopes}
/// — discovers endpoints and completes, identical to a preset.
#[tokio::test]
async fn custom_issuer_from_settings() {
    let issuer = MockIssuer::start().await;
    let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
    let c = http();

    // A settings-defined issuer carries nothing but the three secret-free fields (D-10).
    let config = IssuerConfig {
        issuer_url: issuer.issuer_url(),
        client_id: issuer.client_id(),
        scopes: vec!["openid".into(), "email".into()],
    };

    let flow = OidcFlow::begin(&config, store.clone(), Registry::new(), "custom-issuer")
        .await
        .expect("03-12: begin custom-issuer flow"); // RED until 03-12
    drive_browser(&c, flow.authorize_url()).await;
    let status = flow.wait().await.expect("03-12: custom issuer completes");
    assert!(status.signed_in, "03-12: a custom OIDC issuer must complete via discovery");
}

/// AUTH-02 (03-12): a callback whose `state` does not match the one minted at `begin` is rejected
/// with `auth/state_mismatch` — the CSRF defense from `oauth.rs`.
#[tokio::test]
async fn state_mismatch_rejected() {
    let issuer = MockIssuer::start().await;
    let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
    let c = http();

    let flow = OidcFlow::begin(&oidc_config(&issuer), store.clone(), Registry::new(), "mock-user")
        .await
        .expect("03-12: begin"); // RED until 03-12

    // Deliver a callback with a WRONG state directly to the loopback listener.
    let bad_cb = format!(
        "http://127.0.0.1:{}/callback?code=abc&state=WRONG-STATE&iss={}",
        flow.port(),
        enc(&issuer.issuer_url()),
    );
    let _ = c.get(&bad_cb).send().await;

    let err = flow.wait().await.expect_err("03-12: a mismatched state must be rejected");
    assert!(matches!(err, AuthError::StateMismatch), "03-12: must be auth/state_mismatch, got {err:?}");
}

/// AUTH-02 (03-12, Pitfall 7): the GitHub-style OAuth2-only path completes WITHOUT discovery or an
/// id_token — the status is `OAuth2`, not `Oidc`.
#[tokio::test]
async fn github_oauth2_only_no_idtoken() {
    let issuer = MockIssuer::oauth2_only().await;
    let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
    let c = http();

    let config = IssuerConfig {
        issuer_url: issuer.issuer_url(),
        client_id: issuer.client_id(),
        scopes: vec!["read:user".into(), "user:email".into()],
    };

    let flow = OidcFlow::begin_oauth2(&config, store.clone(), Registry::new(), "github")
        .await
        .expect("03-12: begin oauth2-only flow"); // RED until 03-12
    drive_browser(&c, flow.authorize_url()).await;
    let status = flow.wait().await.expect("03-12: oauth2-only completes");

    assert!(status.signed_in, "03-12: GitHub-style sign-in must complete");
    assert_eq!(status.kind, AuthKind::OAuth2, "03-12: oauth2-only yields an OAuth2 status (no id_token)");
}

/// AUTH-04 (03-12, D-13): after a successful flow, the token bundle is in the keychain under
/// `sync-auth:<key_id>` and was NEVER returned to the caller — `AuthStatus` is secret-free by type
/// (`TokenBundle` is non-`Serialize`), so the only place a token can land is the keychain.
#[tokio::test]
async fn tokens_land_in_keychain_not_returned() {
    let issuer = MockIssuer::start().await;
    let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
    let c = http();
    let key_id = "mock-user";

    let key = token_secret_key(key_id).expect("keychain key");
    assert!(store.get(&key).unwrap().is_none(), "no bundle before sign-in");

    let flow = OidcFlow::begin(&oidc_config(&issuer), store.clone(), Registry::new(), key_id)
        .await
        .expect("03-12: begin"); // RED until 03-12
    drive_browser(&c, flow.authorize_url()).await;
    let status = flow.wait().await.expect("03-12: completes");

    assert!(status.signed_in);
    assert!(
        store.get(&key).unwrap().is_some(),
        "03-12: the token bundle must be stored in the keychain under sync-auth:{key_id}",
    );
    // The status carries no token — only booleans + a subject (secret-free, D-13).
    let json = serde_json::to_string(&status).unwrap();
    assert!(!json.contains("access"), "03-12: status must not leak a token: {json}");
}
