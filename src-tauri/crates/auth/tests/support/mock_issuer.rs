//! Mock OIDC / OAuth2 issuer for the auth suites (plan 03-03, AUTH-02/03, D-10).
//!
//! A real, drivable fixture (NOT the system under test): it serves an OIDC discovery document, a
//! PKCE-enforcing `/authorize`, a `/token` that verifies the PKCE `code_verifier`, and a `/jwks`
//! carrying the RS256 public key the `id_token` is signed with — so 03-12's discovery + PKCE
//! loopback flow is exercised offline against a local port (no real Google/GitHub/Microsoft).
//!
//! Security realism (threat T-03-03-2): `/authorize` rejects a request lacking a `state` or an S256
//! `code_challenge`; `/token` recomputes the S256 challenge from the presented `code_verifier` and
//! rejects a mismatch. PKCE is genuinely enforced, not stubbed.
//!
//! `MockIssuer::oauth2_only()` models the GitHub path (03-RESEARCH Pitfall 7): no discovery
//! document, no `/jwks`, and no `id_token` in the token response — just OAuth2 + PKCE.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use axum::{
    body::Bytes,
    extract::State,
    http::{header, HeaderValue, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use openidconnect::core::{CoreJwsSigningAlgorithm, CoreRsaPrivateSigningKey};
use openidconnect::{JsonWebKeyId, PkceCodeChallenge, PkceCodeVerifier, PrivateSigningKey};
use serde_json::{json, Value};

/// Key id shared by the signed id_token header and the published JWK.
const KID: &str = "mock-oidc-key-1";

/// A throwaway 2048-bit RSA key (PKCS#1 PEM). Test-only — never a real credential.
const TEST_RSA_PEM: &str = "-----BEGIN RSA PRIVATE KEY-----
MIIEowIBAAKCAQEA1U6ZHRwvZnFnc66/TYrNzp5LkXi0lozMt5HGJzO0rIuOjHML
CW3dS9ZfBsxa5rc5EcQtugamXiWKC8YPkmRB2fGOuCgOzrgv1R9++ghrz+6+W7hu
kvXYZcf/Ed4yiJDWC5Z4B/3SpIr9C3ZhOMu0lW7mnUzvgRW9v55kynBnmd3LZKHF
rjUTzwjPUauk7c/8vCl62GgxtFFe5eQNf8WZ3rwXggwrQVfHvYJGQLH4dpD3L+zo
8RK18xAIrcvOQ0EbD2HXCgL7cXhg19RrYhKA1s0jG9k3zfgHltIcUqXoWrO8yQ4Q
k98d6aR0QJU3QBImVpdt97bTT3v9lbjqoWtRvQIDAQABAoIBAASHFt+HNe32C0Zp
cUMYM3bAZZ89Xivx6iiDwVG0tCmTcflDBq4/dQ3DWG06Nwjw3uO+WjAgLJwQyB9C
Dk0pSdW/KsXeIWfu54kERaHRPiSbdZ8k/FsSbKXG1IAdfmbnfohsooVptFs5kTx5
WbMm08fDCZJRZaYQsmBLLVC373yhe1ZA0ehgBFlvTt8UYTIYQH2ZL67VyGqbXvLa
cjTWckH6P7kL6SjFKO19PUAjuHEE1r9f4ajK1gr46grjK1JNy2Kq3LIsBYBGhS4I
sHmuV+n2saFoQSKSEEFtvQsaGzh+PWgm52SvqVpdQ88Gq6e6rsCdhb8X0kcZvxIA
jQGeK/ECgYEA/4v19RrgB+1d1qAGVKyG2yybnw+A0OrkTZ815+3dDmwssgJg43eJ
TzKCL8INslw5Hheo7VOZv7/K2tDfdW6ujDSFqvzANZFhs7IxN4Jri5e8AfYf5KP5
D+7I+Sgyhxd2XRpKa3aMnKpH8hDEjMIeTTNU6twh5MP1hxHycllVdtUCgYEA1a91
ABLlLADLbsSXVP09+1Q/GTDP0ClvbmOqXPvE+R+LWQp5dpcC9K22w6GYALL13BxA
6/pHNnYBnr6veB6yFXWUy3MijgYRXb9vQAZeNomwPYYs3h5GEhWIamUu2BbJO/uh
Xu2vnYcXgN0LJzm+woC2ny/6Vgmr3NMpIAvgM0kCgYAvoS+TopG1CInf8e2cJJfy
C+tphyM0TUOGMDGE6/GyuXjPKOBUJTiDeV+IdTvGTagbsr86lMVoVuABTsMHiTyh
RzzOtNNCaLl0G7dOqFFRMFPLbctd+y31yUTOI67fPQFDsx3Bz9O/c4F7XaK0tY2e
R/4A1EzA7cE6jp7Ir1vdjQKBgQDRZ4Bg8iNjW+QASOeEgiebhJPRO+RrOi/ZHhJ1
zMTa3e7Q81LUxGhBH3tbe6BaDwahDY8RsdLXrA0qY/PQ40Phg7itJ8dVJt0d4dxE
AfmRuJzdrf+KLGC+mBt3KHEfkjTic1VQkdznotuFjRjA9/XY5goRNhM8/X1OiiBj
J0AvAQKBgGB4h2IRp0sJXBlk8OWu+KORv64cHopzhXnDleVH2ajZcCa4REwT0r9o
3DSh5HDCPsJ3dy8ZbVE9KtFAcmdAnSRsLPb6WnTiRsD29wMW9P1ixasy+r7QVRs6
8FeivH5OarnBJByrcYc/ewkF+ZXweJ2vOYTKA1FZFkdBA1DKvuVO
-----END RSA PRIVATE KEY-----";

/// Which protocol the issuer speaks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Full OIDC: discovery + jwks + signed id_token (Google/Microsoft/custom).
    Oidc,
    /// OAuth2-only (GitHub): no discovery, no jwks, no id_token.
    OAuth2Only,
}

struct CodeEntry {
    challenge: String,
    nonce: Option<String>,
}

struct Shared {
    base: String,
    client_id: String,
    mode: Mode,
    signing_key: CoreRsaPrivateSigningKey,
    codes: Mutex<HashMap<String, CodeEntry>>,
    refresh: Mutex<HashSet<String>>,
    seq: Mutex<u64>,
}

/// A mock issuer bound to an ephemeral localhost port.
pub struct MockIssuer {
    base: String,
    client_id: String,
    task: tokio::task::JoinHandle<()>,
}

impl MockIssuer {
    /// Full OIDC issuer (discovery + jwks + signed id_token).
    pub async fn start() -> Self {
        Self::spawn(Mode::Oidc).await
    }

    /// OAuth2-only issuer (GitHub-style: no discovery, no id_token).
    pub async fn oauth2_only() -> Self {
        Self::spawn(Mode::OAuth2Only).await
    }

    async fn spawn(mode: Mode) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().expect("local addr");
        let base = format!("http://{addr}");
        let client_id = "mock-client-id".to_string();
        let signing_key =
            CoreRsaPrivateSigningKey::from_pem(TEST_RSA_PEM, Some(JsonWebKeyId::new(KID.to_string())))
                .expect("load test RSA key");

        let shared = Arc::new(Shared {
            base: base.clone(),
            client_id: client_id.clone(),
            mode,
            signing_key,
            codes: Mutex::new(HashMap::new()),
            refresh: Mutex::new(HashSet::new()),
            seq: Mutex::new(0),
        });

        let app = Router::new()
            .route("/.well-known/openid-configuration", get(discovery))
            .route("/authorize", get(authorize))
            .route("/token", post(token))
            .route("/jwks", get(jwks))
            .with_state(shared);

        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        Self { base, client_id, task }
    }

    /// The issuer identifier (OIDC `iss`) — the base URL.
    pub fn issuer_url(&self) -> String {
        self.base.clone()
    }

    /// The public PKCE client id this fixture accepts.
    pub fn client_id(&self) -> String {
        self.client_id.clone()
    }

    /// Convenience: the discovery document URL (404s in `oauth2_only` mode).
    pub fn discovery_url(&self) -> String {
        format!("{}/.well-known/openid-configuration", self.base)
    }
}

impl Drop for MockIssuer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn discovery(State(s): State<Arc<Shared>>) -> Response {
    if s.mode != Mode::Oidc {
        return StatusCode::NOT_FOUND.into_response(); // OAuth2-only has no discovery (Pitfall 7)
    }
    axum::Json(json!({
        "issuer": s.base,
        "authorization_endpoint": format!("{}/authorize", s.base),
        "token_endpoint": format!("{}/token", s.base),
        "jwks_uri": format!("{}/jwks", s.base),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"],
        "code_challenge_methods_supported": ["S256"],
        "scopes_supported": ["openid", "email", "profile"],
        "token_endpoint_auth_methods_supported": ["none"],
    }))
    .into_response()
}

async fn authorize(State(s): State<Arc<Shared>>, uri: Uri) -> Response {
    let q = form(uri.query().unwrap_or(""));
    let (Some(redirect), Some(state)) = (q.get("redirect_uri"), q.get("state")) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // PKCE is mandatory (T-03-03-2): require an S256 code_challenge.
    if q.get("code_challenge_method").map(String::as_str) != Some("S256")
        || !q.contains_key("code_challenge")
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let challenge = q.get("code_challenge").cloned().unwrap_or_default();

    let code = {
        let mut seq = s.seq.lock().unwrap();
        *seq += 1;
        format!("code_{}", *seq)
    };
    s.codes
        .lock()
        .unwrap()
        .insert(code.clone(), CodeEntry { challenge, nonce: q.get("nonce").cloned() });

    // Echo `state` and include the RFC 9207 `iss` so the client's mix-up defenses pass.
    let loc = format!(
        "{redirect}?code={}&state={}&iss={}",
        pct_encode(&code),
        pct_encode(state),
        pct_encode(&s.base),
    );
    (StatusCode::FOUND, [(header::LOCATION, HeaderValue::from_str(&loc).unwrap())]).into_response()
}

async fn token(State(s): State<Arc<Shared>>, body: Bytes) -> Response {
    let f = form(&String::from_utf8_lossy(&body));
    match f.get("grant_type").map(String::as_str).unwrap_or("") {
        "authorization_code" => {
            let (Some(code), Some(verifier)) = (f.get("code"), f.get("code_verifier")) else {
                return bad("invalid_request");
            };
            let Some(entry) = s.codes.lock().unwrap().remove(code) else {
                return bad("invalid_grant");
            };
            // Real PKCE verification: recompute S256(verifier) and compare to the stored challenge.
            let computed =
                PkceCodeChallenge::from_code_verifier_sha256(&PkceCodeVerifier::new(verifier.clone()));
            if computed.as_str() != entry.challenge {
                return bad("invalid_grant");
            }
            issue(&s, entry.nonce.as_deref())
        }
        "refresh_token" => {
            let Some(rt) = f.get("refresh_token") else {
                return bad("invalid_request");
            };
            if !s.refresh.lock().unwrap().contains(rt) {
                return bad("invalid_grant");
            }
            issue(&s, None)
        }
        _ => bad("unsupported_grant_type"),
    }
}

async fn jwks(State(s): State<Arc<Shared>>) -> Response {
    if s.mode != Mode::Oidc {
        return StatusCode::NOT_FOUND.into_response();
    }
    let jwk = serde_json::to_value(s.signing_key.as_verification_key()).expect("jwk to json");
    axum::Json(json!({ "keys": [jwk] })).into_response()
}

fn issue(s: &Shared, nonce: Option<&str>) -> Response {
    let (access, refresh) = {
        let mut seq = s.seq.lock().unwrap();
        *seq += 1;
        (format!("access_{}", *seq), format!("refresh_{}", *seq))
    };
    s.refresh.lock().unwrap().insert(refresh.clone());

    let mut body = json!({
        "access_token": access,
        "token_type": "Bearer",
        "expires_in": 3600,
        "refresh_token": refresh,
        "scope": "openid email profile",
    });
    if s.mode == Mode::Oidc {
        body["id_token"] = Value::String(mint_id_token(s, nonce));
    }
    axum::Json(body).into_response()
}

/// A real RS256-signed JWS using the embedded test key (verifiable against `/jwks`).
fn mint_id_token(s: &Shared, nonce: Option<&str>) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();

    let header = json!({ "alg": "RS256", "typ": "JWT", "kid": KID });
    let mut claims = json!({
        "iss": s.base,
        "sub": "mock-subject-1234",
        "aud": s.client_id,
        "exp": now + 3600,
        "iat": now,
        "email": "user@example.com",
        "email_verified": true,
    });
    if let Some(n) = nonce {
        claims["nonce"] = Value::String(n.to_string());
    }

    let signing_input = format!(
        "{}.{}",
        b64url(header.to_string().as_bytes()),
        b64url(claims.to_string().as_bytes()),
    );
    let sig = s
        .signing_key
        .sign(&CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256, signing_input.as_bytes())
        .expect("sign id_token");
    format!("{signing_input}.{}", b64url(&sig))
}

fn bad(err: &str) -> Response {
    (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": err }))).into_response()
}

// ---- helpers (base64url + form parsing, no extra deps) --------------------------------------

/// base64url without padding (RFC 4648 §5), as JWS compact serialization requires.
fn b64url(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        let n = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(T[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(T[(n & 63) as usize] as char);
        }
    }
    out
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                let h = std::str::from_utf8(&b[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok());
                match h {
                    Some(v) => {
                        out.push(v);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn pct_encode(s: &str) -> String {
    s.bytes()
        .map(|c| match c {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (c as char).to_string(),
            _ => format!("%{c:02X}"),
        })
        .collect()
}

fn form(s: &str) -> HashMap<String, String> {
    s.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (pct_decode(k), pct_decode(v))
        })
        .collect()
}
