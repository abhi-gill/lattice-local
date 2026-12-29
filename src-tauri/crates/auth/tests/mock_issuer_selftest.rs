//! Self-test for the mock OIDC/OAuth2 issuer (plan 03-03).
//!
//! Required so cargo compiles `tests/support/*`. It drives the full discovery + PKCE loopback flow
//! over real reqwest 0.13 to prove the fixture a real client (03-12) will exercise actually works,
//! and that PKCE is genuinely enforced (T-03-03-2).
//!
//! Note: the tree's reqwest 0.13 is built without the `query`/`form` features (D-02 feature set), so
//! requests are assembled with manual URL-encoding + a urlencoded body via the always-available
//! `.body()` / `.header()` methods.

mod support;

use openidconnect::PkceCodeChallenge;
use support::mock_issuer::MockIssuer;

fn http() -> reqwest::Client {
    support::install_ring();
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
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

/// Build an `application/x-www-form-urlencoded` string from key/value pairs.
fn urlencoded(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

async fn post_form(c: &reqwest::Client, url: &str, pairs: &[(&str, &str)]) -> reqwest::Response {
    c.post(url)
        .header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(urlencoded(pairs))
        .send()
        .await
        .unwrap()
}

fn code_from_location(loc: &str) -> String {
    loc.split("code=").nth(1).unwrap().split('&').next().unwrap().to_string()
}

#[tokio::test]
async fn oidc_discovery_authorize_token_pkce_happy_path() {
    let issuer = MockIssuer::start().await;
    let c = http();

    // 1. Discovery document.
    let disco: serde_json::Value =
        c.get(issuer.discovery_url()).send().await.unwrap().json().await.unwrap();
    assert_eq!(disco["issuer"], issuer.issuer_url());
    assert_eq!(disco["code_challenge_methods_supported"][0], "S256");
    assert_eq!(disco["id_token_signing_alg_values_supported"][0], "RS256");
    let authorize = disco["authorization_endpoint"].as_str().unwrap().to_string();
    let token = disco["token_endpoint"].as_str().unwrap().to_string();
    let jwks_uri = disco["jwks_uri"].as_str().unwrap().to_string();

    // 2. PKCE pair + authorize -> 302 carrying code, state, and RFC 9207 iss.
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let cid = issuer.client_id();
    let url = format!(
        "{authorize}?{}",
        urlencoded(&[
            ("response_type", "code"),
            ("client_id", cid.as_str()),
            ("redirect_uri", "http://127.0.0.1:0/callback"),
            ("state", "xyz-state"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("scope", "openid email profile"),
            ("nonce", "nonce-123"),
        ])
    );
    let resp = c.get(&url).send().await.unwrap();
    assert_eq!(resp.status().as_u16(), 302);
    let loc = resp.headers().get("location").unwrap().to_str().unwrap().to_string();
    assert!(loc.contains("state=xyz-state"), "state must be echoed: {loc}");
    assert!(loc.contains("iss="), "RFC 9207 iss must be present: {loc}");
    let code = code_from_location(&loc);

    // 3. Token with the matching code_verifier -> access + refresh + signed id_token.
    let tok: serde_json::Value = post_form(
        &c,
        &token,
        &[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("code_verifier", verifier.secret().as_str()),
            ("redirect_uri", "http://127.0.0.1:0/callback"),
            ("client_id", cid.as_str()),
        ],
    )
    .await
    .json()
    .await
    .unwrap();
    assert!(tok["access_token"].as_str().unwrap().starts_with("access_"));
    assert!(tok["refresh_token"].as_str().unwrap().starts_with("refresh_"));
    let id_token = tok["id_token"].as_str().expect("id_token present in OIDC mode");
    assert_eq!(id_token.split('.').count(), 3, "id_token must be a 3-part JWS");

    // 4. JWKS publishes the key the id_token header names.
    let jwks: serde_json::Value = c.get(&jwks_uri).send().await.unwrap().json().await.unwrap();
    assert_eq!(jwks["keys"][0]["kid"], "mock-oidc-key-1");
    assert_eq!(jwks["keys"][0]["kty"], "RSA");
}

#[tokio::test]
async fn token_rejects_a_wrong_pkce_verifier() {
    let issuer = MockIssuer::start().await;
    let c = http();
    let authorize = format!("{}/authorize", issuer.issuer_url());

    // Missing code_challenge is rejected outright.
    let missing_url = format!(
        "{authorize}?{}",
        urlencoded(&[("response_type", "code"), ("redirect_uri", "http://x/cb"), ("state", "s")])
    );
    assert_eq!(c.get(&missing_url).send().await.unwrap().status().as_u16(), 400);

    // A valid authorize, then /token with the WRONG verifier -> invalid_grant.
    let (challenge, _real_verifier) = PkceCodeChallenge::new_random_sha256();
    let cid = issuer.client_id();
    let url = format!(
        "{authorize}?{}",
        urlencoded(&[
            ("response_type", "code"),
            ("client_id", cid.as_str()),
            ("redirect_uri", "http://127.0.0.1:0/cb"),
            ("state", "s"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
        ])
    );
    let resp = c.get(&url).send().await.unwrap();
    let code = code_from_location(resp.headers().get("location").unwrap().to_str().unwrap());

    let token = format!("{}/token", issuer.issuer_url());
    let bad = post_form(
        &c,
        &token,
        &[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("code_verifier", "a-wrong-verifier-a-wrong-verifier-wrong-1234"),
        ],
    )
    .await;
    assert_eq!(bad.status().as_u16(), 400, "wrong PKCE verifier must be rejected");
}

#[tokio::test]
async fn oauth2_only_omits_discovery_and_id_token() {
    let issuer = MockIssuer::oauth2_only().await;
    let c = http();

    // No discovery document in GitHub-style mode.
    assert_eq!(c.get(issuer.discovery_url()).send().await.unwrap().status().as_u16(), 404);

    // authorize + token still work with PKCE, but no id_token is issued.
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let cid = issuer.client_id();
    let authorize = format!("{}/authorize", issuer.issuer_url());
    let url = format!(
        "{authorize}?{}",
        urlencoded(&[
            ("response_type", "code"),
            ("client_id", cid.as_str()),
            ("redirect_uri", "http://127.0.0.1:0/cb"),
            ("state", "s"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
        ])
    );
    let resp = c.get(&url).send().await.unwrap();
    assert_eq!(resp.status().as_u16(), 302);
    let code = code_from_location(resp.headers().get("location").unwrap().to_str().unwrap());

    let token = format!("{}/token", issuer.issuer_url());
    let tok: serde_json::Value = post_form(
        &c,
        &token,
        &[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("code_verifier", verifier.secret().as_str()),
        ],
    )
    .await
    .json()
    .await
    .unwrap();
    assert!(tok["access_token"].is_string());
    assert!(tok["id_token"].is_null(), "oauth2-only must not issue an id_token");
}
