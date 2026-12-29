//! OIDC discovery + OAuth2 PKCE (S256) loopback sign-in (AUTH-02/03/04, D-10, 03-RESEARCH Pattern 7).
//!
//! Re-skins the `brain-client/src/oauth.rs` discipline — loopback `127.0.0.1:0` redirect, serve ONE
//! static callback (nothing reflected), `state` (CSRF) + RFC 9207 `iss` checks, PKCE S256, keychain
//! token store with redaction — but drives the protocol with `openidconnect` 4 (OIDC discovery +
//! id_token verification) and `oauth2` 5 (GitHub-style, no discovery / no id_token). Both crates run
//! on OUR reqwest 0.13 via a hand-written [`AsyncHttpClient`] bridge (default features off keeps them
//! off their own reqwest, D-02). The resulting [`TokenBundle`] lands ONLY in the OS keychain through
//! [`TokenStore`] (D-13); nothing is ever returned to the webview — [`AuthStatus`] is secret-free.
//!
//! GitHub is handled OAuth2-only (Pitfall 7): [`OidcFlow::begin_oauth2`] performs NO discovery and
//! expects NO id_token, deriving `/authorize` + `/token` from the configured base URL and reporting
//! an [`AuthKind::OAuth2`] status. OIDC providers (Google/Microsoft/custom issuer) use
//! [`OidcFlow::begin`] with discovery and validate the id_token (iss/aud/nonce/signature).
//!
//! SSRF (T-03-12-3): every URL reached from (untrusted) discovery metadata or preset config is vetted
//! by [`loopback::validate_url`] (https or loopback http only) before use, and the HTTP client never
//! follows redirects.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use oauth2::basic::BasicClient;
use oauth2::{
    AuthUrl, AuthorizationCode, ClientId, CsrfToken, PkceCodeChallenge, RedirectUrl, Scope, TokenUrl,
};
use openidconnect::core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata};
use openidconnect::{
    AsyncHttpClient, HttpRequest, HttpResponse, IssuerUrl, Nonce, OAuth2TokenResponse, TokenResponse,
};
use redact::Registry;
use secrets::{SecretKey, SecretString, SecretStore};
use tokio::sync::oneshot;

use crate::error::AuthError;
use crate::loopback::{self, bind, serve_callback, validate_url, FLOW_TIMEOUT};
use crate::store::TokenStore;
use crate::types::{AuthKind, AuthStatus, IssuerConfig};

/// Keychain `kind` under which a sign-in stores its token bundle (D-13). The `id` is the caller's
/// stable account/provider key, so tests and the impl agree on where the bundle lives.
pub const AUTH_SECRET_KIND: &str = "sync-auth";

/// The keychain key a sign-in stores its [`crate::TokenBundle`] under (`sync-auth:<key_id>`, D-13).
pub fn token_secret_key(key_id: &str) -> Result<SecretKey, AuthError> {
    SecretKey::new(AUTH_SECRET_KIND, key_id).map_err(|_| AuthError::Keychain)
}

// ---- HTTP bridge: openidconnect/oauth2 over our reqwest 0.13 (D-02) --------------------------

/// Sanitized bridge error — never carries a URL, header, or body.
#[derive(Debug, thiserror::Error)]
#[error("[auth/http] http transport error")]
struct BridgeError;

/// An [`AsyncHttpClient`] backed by a hardened reqwest 0.13 client (no redirects — SSRF). openidconnect
/// and oauth2 speak `http::Request`/`http::Response<Vec<u8>>`; we translate to/from reqwest here.
struct HttpBridge {
    client: reqwest::Client,
}

impl HttpBridge {
    fn new() -> Result<Self, AuthError> {
        ensure_ring();
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| AuthError::DiscoveryFailed)?;
        Ok(Self { client })
    }
}

impl<'c> AsyncHttpClient<'c> for HttpBridge {
    type Error = BridgeError;
    type Future = Pin<Box<dyn Future<Output = Result<HttpResponse, BridgeError>> + Send + 'c>>;

    fn call(&'c self, request: HttpRequest) -> Self::Future {
        let client = self.client.clone();
        Box::pin(async move { do_call(client, request).await })
    }
}

async fn do_call(client: reqwest::Client, req: HttpRequest) -> Result<HttpResponse, BridgeError> {
    let (parts, body) = req.into_parts();
    let method = reqwest::Method::from_bytes(parts.method.as_str().as_bytes()).map_err(|_| BridgeError)?;
    let mut rb = client.request(method, parts.uri.to_string()).body(body);
    for (name, value) in parts.headers.iter() {
        rb = rb.header(name.as_str(), value.as_bytes());
    }
    let resp = rb.send().await.map_err(|_| BridgeError)?;
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.bytes().await.map_err(|_| BridgeError)?;
    let mut builder = http::Response::builder().status(status.as_u16());
    for (name, value) in headers.iter() {
        builder = builder.header(name.as_str(), value.as_bytes());
    }
    builder.body(bytes.to_vec()).map_err(|_| BridgeError)
}

/// Install the ring crypto provider before building a reqwest client (reqwest is `rustls-no-provider`,
/// D-02). Idempotent.
fn ensure_ring() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

// ---- the flow -------------------------------------------------------------------------------

/// One running IdP sign-in: the loopback listener + token exchange run in a background task; the flow
/// exposes the authorization URL the browser must open and the port it is listening on, and [`wait`]
/// resolves with the (secret-free) sign-in status.
pub struct OidcFlow {
    authorize_url: String,
    port: u16,
    rx: Option<oneshot::Receiver<Result<AuthStatus, AuthError>>>,
    task: tokio::task::JoinHandle<()>,
}

impl OidcFlow {
    /// Begin an OIDC sign-in for `config` (AUTH-02/03): discover endpoints from `config.issuer_url`,
    /// bind a loopback redirect, and build a PKCE S256 authorization URL. On [`wait`] the validated
    /// id_token's subject is reported and the token bundle is stored under `sync-auth:<key_id>`.
    pub async fn begin(
        config: &IssuerConfig,
        store: Arc<dyn SecretStore>,
        registry: Registry,
        key_id: &str,
    ) -> Result<OidcFlow, AuthError> {
        let http = HttpBridge::new()?;
        let issuer_url = config.issuer_url.clone();
        let issuer = IssuerUrl::new(issuer_url.clone()).map_err(|_| AuthError::DiscoveryFailed)?;

        // OIDC discovery (untrusted metadata): fetch the configuration + JWKS, then vet the endpoints.
        let metadata = CoreProviderMetadata::discover_async(issuer, &http)
            .await
            .map_err(|_| AuthError::DiscoveryFailed)?;
        validate_url(metadata.authorization_endpoint().url())?;
        if let Some(token_ep) = metadata.token_endpoint() {
            validate_url(token_ep.url())?;
        }

        let (listener, port, redirect) = bind().await?;
        let client = CoreClient::from_provider_metadata(
            metadata,
            ClientId::new(config.client_id.clone()),
            None, // public PKCE client — no client secret (D-10)
        )
        .set_redirect_uri(RedirectUrl::new(redirect).map_err(|_| AuthError::DiscoveryFailed)?);

        let (pkce_challenge, pkce_verifier) = PkceCodeChallenge::new_random_sha256();
        let mut auth_req =
            client.authorize_url(CoreAuthenticationFlow::AuthorizationCode, CsrfToken::new_random, Nonce::new_random);
        for scope in &config.scopes {
            auth_req = auth_req.add_scope(Scope::new(scope.clone()));
        }
        let (auth_url, csrf, nonce) = auth_req.set_pkce_challenge(pkce_challenge).url();
        validate_url(&auth_url)?;

        let expected_state = csrf.secret().clone();
        let key_id = key_id.to_string();
        let (tx, rx) = oneshot::channel();
        // Inline so the (heavily generic) CoreClient type is inferred, never named.
        let task = tokio::spawn(async move {
            let out: Result<AuthStatus, AuthError> = async {
                let cb = serve_callback(listener, FLOW_TIMEOUT).await?;
                let code = validate_callback(cb, &expected_state, &issuer_url)?;
                let token_response = client
                    .exchange_code(AuthorizationCode::new(code))
                    .map_err(|_| AuthError::DiscoveryFailed)?
                    .set_pkce_verifier(pkce_verifier)
                    .request_async(&http)
                    .await
                    .map_err(|_| AuthError::DiscoveryFailed)?;
                // Verify the id_token (signature vs the discovered JWKS, iss/aud/exp, and our nonce).
                let id_token = token_response.id_token().ok_or(AuthError::DiscoveryFailed)?;
                let verifier = client.id_token_verifier();
                let claims =
                    id_token.claims(&verifier, &nonce).map_err(|_| AuthError::DiscoveryFailed)?;
                let subject = claims.subject().as_str().to_string();
                store_bundle(&token_response, store, registry, &key_id)?;
                Ok(AuthStatus { signed_in: true, kind: AuthKind::Oidc, subject: Some(subject) })
            }
            .await;
            let _ = tx.send(out);
        });

        Ok(OidcFlow { authorize_url: auth_url.to_string(), port, rx: Some(rx), task })
    }

    /// Begin a GitHub-style OAuth2 sign-in (AUTH-02, Pitfall 7): NO discovery and NO id_token.
    /// `config.issuer_url` is the base for `/authorize` + `/token`; the status is [`AuthKind::OAuth2`].
    pub async fn begin_oauth2(
        config: &IssuerConfig,
        store: Arc<dyn SecretStore>,
        registry: Registry,
        key_id: &str,
    ) -> Result<OidcFlow, AuthError> {
        let http = HttpBridge::new()?;
        let issuer_url = config.issuer_url.trim_end_matches('/').to_string();
        let auth_uri =
            AuthUrl::new(format!("{issuer_url}/authorize")).map_err(|_| AuthError::DiscoveryFailed)?;
        let token_uri =
            TokenUrl::new(format!("{issuer_url}/token")).map_err(|_| AuthError::DiscoveryFailed)?;
        validate_url(auth_uri.url())?;
        validate_url(token_uri.url())?;

        let (listener, port, redirect) = bind().await?;
        let client = BasicClient::new(ClientId::new(config.client_id.clone()))
            .set_auth_uri(auth_uri)
            .set_token_uri(token_uri)
            .set_redirect_uri(RedirectUrl::new(redirect).map_err(|_| AuthError::DiscoveryFailed)?);

        let (pkce_challenge, pkce_verifier) = PkceCodeChallenge::new_random_sha256();
        let mut auth_req = client.authorize_url(CsrfToken::new_random);
        for scope in &config.scopes {
            auth_req = auth_req.add_scope(Scope::new(scope.clone()));
        }
        let (auth_url, csrf) = auth_req.set_pkce_challenge(pkce_challenge).url();
        validate_url(&auth_url)?;

        let expected_state = csrf.secret().clone();
        let key_id = key_id.to_string();
        let (tx, rx) = oneshot::channel();
        // Inline so the generic BasicClient type is inferred, never named.
        let task = tokio::spawn(async move {
            let out: Result<AuthStatus, AuthError> = async {
                let cb = serve_callback(listener, FLOW_TIMEOUT).await?;
                let code = validate_callback(cb, &expected_state, &issuer_url)?;
                let token_response = client
                    .exchange_code(AuthorizationCode::new(code))
                    .set_pkce_verifier(pkce_verifier)
                    .request_async(&http)
                    .await
                    .map_err(|_| AuthError::DiscoveryFailed)?;
                // OAuth2-only (GitHub): there is no id_token to validate (Pitfall 7).
                store_bundle(&token_response, store, registry, &key_id)?;
                Ok(AuthStatus { signed_in: true, kind: AuthKind::OAuth2, subject: None })
            }
            .await;
            let _ = tx.send(out);
        });

        Ok(OidcFlow { authorize_url: auth_url.to_string(), port, rx: Some(rx), task })
    }

    /// The authorization URL the browser (or the test's reqwest) opens; it already carries the
    /// loopback `redirect_uri`, PKCE `code_challenge`, and `state`.
    pub fn authorize_url(&self) -> &str {
        &self.authorize_url
    }

    /// The loopback callback port this flow is listening on.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Await the loopback callback, the validation, the token exchange, and the keychain store; return
    /// the secret-free sign-in status.
    pub async fn wait(mut self) -> Result<AuthStatus, AuthError> {
        let rx = self.rx.take().ok_or(AuthError::DiscoveryFailed)?;
        rx.await.unwrap_or(Err(AuthError::DiscoveryFailed))
    }
}

impl Drop for OidcFlow {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Validate the loopback callback's `state` (CSRF) and RFC 9207 `iss` (IdP mix-up), returning the
/// authorization `code` on success. Both mismatches collapse to [`AuthError::StateMismatch`] — the
/// mix-up/CSRF defense family from oauth.rs (T-03-12-1).
fn validate_callback(cb: loopback::Callback, expected_state: &str, issuer_url: &str) -> Result<String, AuthError> {
    if cb.denied {
        return Err(AuthError::DiscoveryFailed);
    }
    let (Some(code), Some(state)) = (cb.code, cb.state) else {
        return Err(AuthError::DiscoveryFailed);
    };
    if state != expected_state {
        return Err(AuthError::StateMismatch);
    }
    // RFC 9207: if the IdP returned `iss`, it MUST match the issuer we started the flow with.
    if let Some(iss) = cb.iss {
        if iss != issuer_url {
            return Err(AuthError::StateMismatch);
        }
    }
    Ok(code)
}

/// Pull the access (+ optional refresh) token out of a token response and persist it keychain-only.
fn store_bundle<TR>(
    token_response: &TR,
    store: Arc<dyn SecretStore>,
    registry: Registry,
    key_id: &str,
) -> Result<(), AuthError>
where
    TR: OAuth2TokenResponse,
{
    let access = token_response.access_token().secret().to_string();
    let refresh = token_response.refresh_token().map(|r| r.secret().to_string());
    let bundle = crate::types::TokenBundle::new(
        SecretString::from(access),
        refresh.map(SecretString::from),
    );
    TokenStore::new(store, registry, key_id)?.save(&bundle)
}
