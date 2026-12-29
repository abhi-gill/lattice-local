//! OAuth 2.1 sign-in for brains (plan 04-25, D-11).
//!
//! Each brain gets its own rmcp `AuthorizationManager` and its own keychain entry
//! `brain-oauth:<id>`. The access and refresh tokens are written and read only here (through the
//! rmcp `CredentialStore` trait) and by `auth.rs` for purging; they never leave Rust.
//!
//! Flow (RFC 9728 / 8414 discovery, dynamic registration, PKCE S256, resource indicator and the
//! RFC 9207 issuer check are performed by rmcp):
//! 1. bind a loopback listener on `127.0.0.1:0`; the redirect URI is `http://127.0.0.1:<port>/callback`
//! 2. obtain the authorization URL and hand it to the injected opener (the system browser)
//! 3. serve exactly one `GET /callback` (static reply, nothing reflected), validate `state`,
//!    exchange the code; rmcp saves the bundle through `KeychainCredentialStore`
//!
//! Errors are static codes; no server text, URL or token is ever put in an error or a log line.

use crate::config::{AuthKind, BrainConfig, Transport};
use crate::error::BrainError;
use crate::id::BrainId;
use crate::netpolicy::{ensure_ring_provider, validate_endpoint};
use async_trait::async_trait;
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, AuthorizationRequest, AuthorizationSession, CredentialStore,
    StoredCredentials,
};
use secrets::{ExposeSecret, SecretKey, SecretStore, SecretString};
use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

/// How long the user has to finish the browser step.
pub const FLOW_TIMEOUT: Duration = Duration::from_secs(300);
/// Upper bound for discovery, registration and building the authorization URL.
const SETUP_TIMEOUT: Duration = Duration::from_secs(30);
/// Upper bound for re-attaching a stored bundle at connect time (metadata discovery).
const ATTACH_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_REQUEST_BYTES: usize = 8192;
const REQUEST_READ_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_BUNDLE_BYTES: usize = 32 * 1024;
const MAX_AUTH_URL_LEN: usize = 4096;

fn oauth_key(id: &BrainId) -> Result<SecretKey, BrainError> {
    SecretKey::new("brain-oauth", id.as_str()).map_err(|_| BrainError::Internal)
}

fn store_err(msg: &str) -> AuthError {
    AuthError::CredentialStoreError(msg.to_string())
}

// ---- credential store -----------------------------------------------------------------------

/// rmcp credential store over the OS keychain, bound to ONE brain id.
pub struct KeychainCredentialStore {
    store: Arc<dyn SecretStore>,
    key: SecretKey,
    registry: redact::Registry,
}

impl KeychainCredentialStore {
    pub fn new(store: Arc<dyn SecretStore>, id: BrainId, registry: redact::Registry) -> Result<Self, BrainError> {
        Ok(Self { store, key: oauth_key(&id)?, registry })
    }

    /// Registers every secret-bearing string of a bundle for log redaction.
    fn register(&self, v: &serde_json::Value) {
        let Some(t) = v.get("token_response") else { return };
        for field in ["access_token", "refresh_token", "id_token"] {
            if let Some(s) = t.get(field).and_then(|x| x.as_str()) {
                if !s.is_empty() {
                    self.registry.register(s);
                }
            }
        }
    }
}

/// Drops top-level null and empty-array members: a compact bundle fits a Windows credential blob.
fn compact(v: &mut serde_json::Value) {
    if let Some(o) = v.as_object_mut() {
        o.retain(|_, x| !(x.is_null() || x.as_array().is_some_and(|a| a.is_empty())));
    }
}

#[async_trait]
impl CredentialStore for KeychainCredentialStore {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let Some(raw) = self.store.get(&self.key).map_err(|_| store_err("keychain read"))? else {
            return Ok(None);
        };
        let v: serde_json::Value =
            serde_json::from_str(raw.expose_secret()).map_err(|_| store_err("stored bundle unreadable"))?;
        self.register(&v);
        let creds: StoredCredentials =
            serde_json::from_value(v).map_err(|_| store_err("stored bundle unreadable"))?;
        Ok(Some(creds))
    }

    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        let mut v = serde_json::to_value(&credentials).map_err(|_| store_err("bundle encode"))?;
        compact(&mut v);
        // Register BEFORE the value touches the store, so even a failing call cannot leak it.
        self.register(&v);
        let s = serde_json::to_string(&v).map_err(|_| store_err("bundle encode"))?;
        if s.len() > MAX_BUNDLE_BYTES {
            return Err(store_err("bundle too large"));
        }
        self.store.set(&self.key, SecretString::from(s)).map_err(|_| store_err("keychain write"))
    }

    async fn clear(&self) -> Result<(), AuthError> {
        self.store.delete(&self.key).map_err(|_| store_err("keychain delete"))
    }
}

// ---- managers -------------------------------------------------------------------------------

fn map_auth_error(e: &AuthError) -> BrainError {
    match e {
        AuthError::AuthorizationRequired | AuthError::TokenRefreshRejected(_) => BrainError::AuthRequired,
        AuthError::HttpError(_) => BrainError::Offline,
        AuthError::CredentialStoreError(_) => BrainError::Internal,
        _ => BrainError::Invalid("oauth setup failed"),
    }
}

async fn new_manager(url: Url, allow_private: bool) -> Result<AuthorizationManager, BrainError> {
    ensure_ring_provider();
    let m = if allow_private {
        AuthorizationManager::new_allowing_private_addresses(url).await
    } else {
        AuthorizationManager::new(url).await
    };
    m.map_err(|e| map_auth_error(&e))
}

fn check_oauth_brain(cfg: &BrainConfig) -> Result<(), BrainError> {
    if cfg.auth != AuthKind::OAuth {
        return Err(BrainError::Invalid("brain does not use oauth"));
    }
    if cfg.transport != Transport::Http {
        return Err(BrainError::Invalid("oauth needs an http brain"));
    }
    Ok(())
}

/// The manager a connected session uses: bound to this brain's endpoint and keychain entry, with
/// the stored client and tokens loaded (and refreshed on demand). A brain with no stored bundle is
/// `AuthRequired` WITHOUT any network use, so nothing is sent to an endpoint that was never signed in.
pub async fn attach(
    cfg: &BrainConfig,
    store: Arc<dyn SecretStore>,
    registry: redact::Registry,
) -> Result<AuthorizationManager, BrainError> {
    check_oauth_brain(cfg)?;
    let creds = KeychainCredentialStore::new(store, cfg.id.clone(), registry)?;
    match creds.load().await {
        Ok(Some(c)) if c.token_response.is_some() => {}
        Ok(_) => return Err(BrainError::AuthRequired),
        Err(_) => return Err(BrainError::Internal),
    }
    let url = validate_endpoint(&cfg.endpoint, cfg.allow_private_network)?;
    let mut mgr = new_manager(url, cfg.allow_private_network).await?;
    mgr.set_credential_store(creds);
    match tokio::time::timeout(ATTACH_TIMEOUT, mgr.initialize_from_store()).await {
        Err(_) => Err(BrainError::Offline),
        Ok(Ok(true)) => Ok(mgr),
        Ok(Ok(false)) => Err(BrainError::AuthRequired),
        Ok(Err(e)) => Err(map_auth_error(&e)),
    }
}

// ---- authorization URL check ----------------------------------------------------------------

/// The authorization URL comes from discovered (untrusted) metadata: only `https`, or loopback
/// `http` when the brain itself is allowed to be on a private network, may reach the browser.
pub fn validate_auth_url(u: &Url, allow_private: bool) -> Result<(), BrainError> {
    if u.as_str().len() > MAX_AUTH_URL_LEN || !u.username().is_empty() || u.password().is_some() {
        return Err(BrainError::Invalid("authorization url"));
    }
    match u.scheme() {
        "https" => Ok(()),
        "http" if allow_private => {
            let loopback = match u.host() {
                Some(url::Host::Ipv4(a)) => IpAddr::V4(a).is_loopback(),
                Some(url::Host::Ipv6(a)) => IpAddr::V6(a).is_loopback(),
                Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
                None => false,
            };
            if loopback {
                Ok(())
            } else {
                Err(BrainError::Invalid("authorization url"))
            }
        }
        _ => Err(BrainError::Invalid("authorization url")),
    }
}

// ---- loopback callback ----------------------------------------------------------------------

/// Shown in the browser tab. Fixed text: nothing from the request is ever reflected.
const DONE_PAGE: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>Lattice</title></head>\
<body><p>You can close this tab and return to Lattice.</p></body></html>";

fn response(status: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: default-src 'none'\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

#[derive(Debug, Default)]
struct Callback {
    code: Option<String>,
    state: Option<String>,
    iss: Option<String>,
    denied: bool,
}

/// Reads the request line of one connection. `None` when it is not a plain bounded HTTP request.
async fn read_request_line(sock: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::with_capacity(512);
    let mut chunk = [0u8; 512];
    let read = async {
        loop {
            let n = sock.read(&mut chunk).await.ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.windows(2).any(|w| w == b"\r\n") {
                return Some(());
            }
            if buf.len() >= MAX_REQUEST_BYTES {
                return None;
            }
        }
    };
    tokio::time::timeout(REQUEST_READ_TIMEOUT, read).await.ok()??;
    let end = buf.windows(2).position(|w| w == b"\r\n")?;
    String::from_utf8(buf[..end].to_vec()).ok()
}

fn parse_callback(line: &str) -> Option<Callback> {
    let mut parts = line.split(' ');
    let (method, target, version) = (parts.next()?, parts.next()?, parts.next()?);
    if method != "GET" || !version.starts_with("HTTP/1.") || parts.next().is_some() {
        return None;
    }
    let u = Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    if u.path() != "/callback" {
        return None;
    }
    let mut cb = Callback::default();
    for (k, v) in u.query_pairs() {
        match k.as_ref() {
            "code" => cb.code = Some(v.into_owned()),
            "state" => cb.state = Some(v.into_owned()),
            "iss" => cb.iss = Some(v.into_owned()),
            "error" => cb.denied = true,
            _ => {}
        }
    }
    Some(cb)
}

/// Serves connections until ONE valid `GET /callback` arrives (or the deadline passes). Other
/// requests (favicon, probes, non-loopback peers) never end the flow. The listener is consumed and
/// so closed when this returns.
async fn serve_callback(listener: TcpListener, timeout: Duration) -> Result<Callback, BrainError> {
    let accept_loop = async {
        loop {
            let Ok((mut sock, peer)) = listener.accept().await else {
                return Err(BrainError::Internal);
            };
            if !peer.ip().is_loopback() {
                continue;
            }
            let Some(line) = read_request_line(&mut sock).await else {
                let _ = sock.write_all(&response("400 Bad Request", DONE_PAGE)).await;
                continue;
            };
            match parse_callback(&line) {
                Some(cb) => {
                    let _ = sock.write_all(&response("200 OK", DONE_PAGE)).await;
                    let _ = sock.shutdown().await;
                    return Ok(cb);
                }
                None => {
                    let _ = sock.write_all(&response("404 Not Found", DONE_PAGE)).await;
                }
            }
        }
    };
    match tokio::time::timeout(timeout, accept_loop).await {
        Ok(r) => r,
        Err(_) => Err(BrainError::Invalid("sign-in timed out")),
    }
}

// ---- flow -----------------------------------------------------------------------------------

/// Launches the system browser for an already validated authorization URL.
pub type Opener = Box<dyn Fn(&Url) -> Result<(), BrainError> + Send + Sync>;

fn active() -> &'static Mutex<HashSet<String>> {
    static A: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    A.get_or_init(Default::default)
}

/// Marks a brain as having a flow in progress until dropped.
struct FlowGuard(String);

impl FlowGuard {
    fn acquire(id: &BrainId) -> Result<Self, BrainError> {
        let mut g = active().lock().unwrap_or_else(|p| p.into_inner());
        if !g.insert(id.as_str().to_string()) {
            return Err(BrainError::Invalid("sign-in already in progress"));
        }
        Ok(Self(id.as_str().to_string()))
    }
}

impl Drop for FlowGuard {
    fn drop(&mut self) {
        active().lock().unwrap_or_else(|p| p.into_inner()).remove(&self.0);
    }
}

/// One running sign-in for one brain.
pub struct OAuthFlow {
    port: u16,
    task: tokio::task::JoinHandle<()>,
    result: Option<tokio::sync::oneshot::Receiver<Result<(), BrainError>>>,
}

impl OAuthFlow {
    /// Starts a sign-in with the standard 5-minute timeout.
    pub async fn begin(
        cfg: &BrainConfig,
        store: Arc<dyn SecretStore>,
        registry: redact::Registry,
        opener: Opener,
    ) -> Result<OAuthFlow, BrainError> {
        Self::begin_with(cfg, store, registry, opener, FLOW_TIMEOUT).await
    }

    pub async fn begin_with(
        cfg: &BrainConfig,
        store: Arc<dyn SecretStore>,
        registry: redact::Registry,
        opener: Opener,
        timeout: Duration,
    ) -> Result<OAuthFlow, BrainError> {
        check_oauth_brain(cfg)?;
        let url = validate_endpoint(&cfg.endpoint, cfg.allow_private_network)?;
        let guard = FlowGuard::acquire(&cfg.id)?;
        let creds = KeychainCredentialStore::new(store, cfg.id.clone(), registry)?;

        // Bind first: the redirect URI needs the port. 127.0.0.1 only, never 0.0.0.0 or ::.
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|_| BrainError::Internal)?;
        let port = listener.local_addr().map_err(|_| BrainError::Internal)?.port();
        let redirect = format!("http://127.0.0.1:{port}/callback");

        let setup = async {
            let mut mgr = new_manager(url, cfg.allow_private_network).await?;
            mgr.set_credential_store(creds);
            let resolution = mgr.resolve_metadata().await.map_err(|e| map_auth_error(&e))?;
            mgr.set_metadata(resolution.metadata);
            let mut req = AuthorizationRequest::new(redirect).with_client_name("Lattice");
            if !cfg.oauth_scopes.is_empty() {
                req = req.with_scopes(cfg.oauth_scopes.clone());
            }
            AuthorizationSession::new(mgr, req)
                .await
                .map_err(|(_, e)| match map_auth_error(&e) {
                    BrainError::Invalid(_) => BrainError::Invalid("oauth registration failed"),
                    other => other,
                })
        };
        let session = match tokio::time::timeout(SETUP_TIMEOUT, setup).await {
            Err(_) => return Err(BrainError::Offline),
            Ok(r) => r?,
        };

        let auth_url = Url::parse(session.get_authorization_url()).map_err(|_| BrainError::Invalid("authorization url"))?;
        validate_auth_url(&auth_url, cfg.allow_private_network)?;
        let expected_state = auth_url
            .query_pairs()
            .find(|(k, _)| k == "state")
            .map(|(_, v)| v.into_owned())
            .filter(|s| !s.is_empty())
            .ok_or(BrainError::Invalid("authorization url"))?;

        opener(&auth_url)?;

        let (tx, rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let _guard = guard;
            let out = async {
                let cb = serve_callback(listener, timeout).await?;
                if cb.denied {
                    return Err(BrainError::Invalid("authorization denied"));
                }
                let (Some(code), Some(state)) = (cb.code, cb.state) else {
                    return Err(BrainError::Invalid("incomplete callback"));
                };
                if state != expected_state {
                    return Err(BrainError::Invalid("state mismatch"));
                }
                session
                    .handle_callback_with_issuer(&code, &state, cb.iss.as_deref())
                    .await
                    .map(|_| ())
                    .map_err(|_| BrainError::Invalid("token exchange failed"))
            }
            .await;
            let _ = tx.send(out);
        });
        Ok(OAuthFlow { port, task, result: Some(rx) })
    }

    /// Loopback port the callback listener is bound to.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Takes the completion receiver (once). It resolves with the flow's outcome, or with a
    /// receive error when the flow was cancelled.
    pub fn take_result(&mut self) -> Option<tokio::sync::oneshot::Receiver<Result<(), BrainError>>> {
        self.result.take()
    }

    /// Waits for the outcome (used where the caller owns the flow).
    pub async fn wait(mut self) -> Result<(), BrainError> {
        let Some(rx) = self.result.take() else { return Err(BrainError::Internal) };
        rx.await.unwrap_or(Err(BrainError::Invalid("cancelled")))
    }

    /// Aborts the flow and returns only after the listener is closed and the brain's flow slot is free.
    pub async fn cancel(mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
    }
}

impl Drop for OAuthFlow {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use secrets::MemoryStore;

    #[test]
    fn auth_url_scheme_rules() {
        let u = |s: &str| Url::parse(s).unwrap();
        assert!(validate_auth_url(&u("https://auth.example.com/authorize?x=1"), false).is_ok());
        assert!(validate_auth_url(&u("http://auth.example.com/authorize"), true).is_err());
        assert!(validate_auth_url(&u("http://127.0.0.1:9/authorize"), false).is_err());
        assert!(validate_auth_url(&u("http://127.0.0.1:9/authorize"), true).is_ok());
        assert!(validate_auth_url(&u("javascript:alert(1)"), true).is_err());
        assert!(validate_auth_url(&u("file:///etc/passwd"), true).is_err());
        assert!(validate_auth_url(&u("https://user:pw@auth.example.com/"), false).is_err());
    }

    #[test]
    fn callback_parsing() {
        let c = parse_callback("GET /callback?code=abc&state=xyz&iss=https%3A%2F%2Fa HTTP/1.1").unwrap();
        assert_eq!((c.code.as_deref(), c.state.as_deref(), c.iss.as_deref()), (Some("abc"), Some("xyz"), Some("https://a")));
        assert!(parse_callback("GET /other?code=a HTTP/1.1").is_none());
        assert!(parse_callback("POST /callback HTTP/1.1").is_none());
        assert!(parse_callback("GET /callback HTTP/1.1 extra").is_none());
        assert!(parse_callback("GET /callback?error=access_denied HTTP/1.1").unwrap().denied);
    }

    #[test]
    fn compact_drops_unused() {
        let mut v = serde_json::json!({"a": 1, "b": null, "c": [], "d": [1]});
        compact(&mut v);
        assert_eq!(v, serde_json::json!({"a": 1, "d": [1]}));
    }

    #[tokio::test]
    async fn store_round_trip_registers_and_clears() {
        let mem = Arc::new(MemoryStore::new());
        let reg = redact::Registry::new();
        let id = BrainId::parse("a").unwrap();
        let s = KeychainCredentialStore::new(mem.clone(), id.clone(), reg.clone()).unwrap();
        assert!(s.load().await.unwrap().is_none());
        let creds: StoredCredentials = serde_json::from_value(serde_json::json!({
            "client_id": "cid",
            "token_response": {"access_token": "access-canary-1234", "token_type": "bearer", "refresh_token": "refresh-canary-5678"},
        }))
        .unwrap();
        s.save(creds).await.unwrap();
        let raw = mem.get(&oauth_key(&id).unwrap()).unwrap().unwrap();
        assert!(!raw.expose_secret().contains("null"));
        let back = s.load().await.unwrap().unwrap();
        assert_eq!(back.client_id, "cid");
        let scrubbed = redact::scrub("x access-canary-1234 y refresh-canary-5678", &reg);
        assert!(!scrubbed.contains("canary"), "{scrubbed}");
        s.clear().await.unwrap();
        assert!(s.load().await.unwrap().is_none());
    }

    #[test]
    fn flow_guard_is_exclusive_and_released() {
        let id = BrainId::parse("guard-unit").unwrap();
        let g = FlowGuard::acquire(&id).unwrap();
        assert!(FlowGuard::acquire(&id).is_err());
        drop(g);
        assert!(FlowGuard::acquire(&id).is_ok());
    }
}
