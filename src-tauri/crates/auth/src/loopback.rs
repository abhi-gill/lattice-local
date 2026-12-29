//! Loopback OAuth/OIDC redirect listener (AUTH-02/03, 03-RESEARCH Pattern 7) — the
//! `brain-client/src/oauth.rs` callback skeleton re-skinned for the auth crate, with NO new
//! production dependency (hand-rolled tokio TCP, same as oauth.rs).
//!
//! Binds `127.0.0.1:0` (loopback only, never `0.0.0.0`/`::`), serves EXACTLY ONE `GET /callback`
//! with a fixed static HTML body that reflects NOTHING from the request, and surfaces the
//! `code`/`state`/`iss` query parameters to the flow. A 5-minute deadline bounds the browser step;
//! non-callback probes (favicon, scanners, non-loopback peers) never end the flow. The `state` (CSRF)
//! and RFC 9207 `iss` checks happen in `oidc.rs` once a callback is captured.
//!
//! Single-flight: each flow owns its own listener bound to a unique ephemeral port and serves one
//! callback before the listener is dropped (closed) — so a flow is inherently single-shot. A
//! process-global per-account lock is intentionally NOT added here: the crate-level test matrix drives
//! several concurrent flows that reuse the same account key, and cross-flow de-duplication for one
//! account is enforced at the command layer (03-16), not in this reusable primitive.

use std::net::IpAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

use crate::error::AuthError;

/// How long the user has to finish the browser step (oauth.rs parity).
pub(crate) const FLOW_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_REQUEST_BYTES: usize = 8192;
const REQUEST_READ_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_AUTH_URL_LEN: usize = 4096;

/// Shown in the browser tab after the redirect. Fixed text: NOTHING from the request is reflected
/// (no code/state/token echo), with a locked-down CSP/referrer policy (oauth.rs parity).
const DONE_PAGE: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>Lattice</title></head>\
<body><p>You can close this tab and return to Lattice.</p></body></html>";

/// The parsed loopback callback (query parameters only; never request headers or body).
#[derive(Debug, Default)]
pub(crate) struct Callback {
    pub(crate) code: Option<String>,
    pub(crate) state: Option<String>,
    pub(crate) iss: Option<String>,
    pub(crate) denied: bool,
}

/// Validate an authorization/endpoint URL reached from (untrusted) discovery or preset config
/// (SSRF mitigation T-03-12-3): only `https`, or loopback `http` (the mock issuer + the real
/// loopback redirect), may be used; no credentials in the URL; bounded length.
pub(crate) fn validate_url(u: &Url) -> Result<(), AuthError> {
    if u.as_str().len() > MAX_AUTH_URL_LEN || !u.username().is_empty() || u.password().is_some() {
        return Err(AuthError::DiscoveryFailed);
    }
    match u.scheme() {
        "https" => Ok(()),
        "http" if is_loopback(u) => Ok(()),
        _ => Err(AuthError::DiscoveryFailed),
    }
}

fn is_loopback(u: &Url) -> bool {
    match u.host() {
        Some(url::Host::Ipv4(a)) => IpAddr::V4(a).is_loopback(),
        Some(url::Host::Ipv6(a)) => IpAddr::V6(a).is_loopback(),
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// Frame a minimal HTTP/1.1 response with a fixed body and hardened headers.
fn response(status: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: default-src 'none'\r\nConnection: close\r\n\r\n{DONE_PAGE}",
        DONE_PAGE.len()
    )
    .into_bytes()
}

/// Read only the request line of one connection. `None` if it is not a plain, bounded HTTP request.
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

/// Parse `GET /callback?...` into a [`Callback`]. Rejects any other method, path, or malformed line.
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

/// Serve connections until ONE valid `GET /callback` arrives (or the deadline passes). The listener
/// is consumed, so it is closed when this returns. Non-callback requests reply 404 and keep waiting.
pub(crate) async fn serve_callback(listener: TcpListener, timeout: Duration) -> Result<Callback, AuthError> {
    let accept_loop = async {
        loop {
            let Ok((mut sock, peer)) = listener.accept().await else {
                return Err(AuthError::DiscoveryFailed);
            };
            if !peer.ip().is_loopback() {
                continue;
            }
            let Some(line) = read_request_line(&mut sock).await else {
                let _ = sock.write_all(&response("400 Bad Request")).await;
                continue;
            };
            match parse_callback(&line) {
                Some(cb) => {
                    let _ = sock.write_all(&response("200 OK")).await;
                    let _ = sock.shutdown().await;
                    return Ok(cb);
                }
                None => {
                    let _ = sock.write_all(&response("404 Not Found")).await;
                }
            }
        }
    };
    // A timed-out browser step maps to the generic IdP-exchange failure code (no secret/URL leaked).
    match tokio::time::timeout(timeout, accept_loop).await {
        Ok(r) => r,
        Err(_) => Err(AuthError::DiscoveryFailed),
    }
}

/// Bind a fresh loopback listener on an ephemeral port; returns it with the redirect URI to register.
pub(crate) async fn bind() -> Result<(TcpListener, u16, String), AuthError> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|_| AuthError::DiscoveryFailed)?;
    let port = listener.local_addr().map_err(|_| AuthError::DiscoveryFailed)?.port();
    Ok((listener, port, format!("http://127.0.0.1:{port}/callback")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_scheme_rules() {
        let u = |s: &str| Url::parse(s).unwrap();
        assert!(validate_url(&u("https://accounts.google.com/authorize?x=1")).is_ok());
        assert!(validate_url(&u("http://127.0.0.1:9/authorize")).is_ok());
        assert!(validate_url(&u("http://localhost:9/authorize")).is_ok());
        assert!(validate_url(&u("http://accounts.example.com/authorize")).is_err());
        assert!(validate_url(&u("https://user:pw@accounts.example.com/")).is_err());
        assert!(validate_url(&u("file:///etc/passwd")).is_err());
    }

    #[test]
    fn callback_parsing_reflects_only_query() {
        let c = parse_callback("GET /callback?code=abc&state=xyz&iss=https%3A%2F%2Fa HTTP/1.1").unwrap();
        assert_eq!((c.code.as_deref(), c.state.as_deref(), c.iss.as_deref()), (Some("abc"), Some("xyz"), Some("https://a")));
        assert!(parse_callback("GET /other?code=a HTTP/1.1").is_none());
        assert!(parse_callback("POST /callback HTTP/1.1").is_none());
        assert!(parse_callback("GET /callback HTTP/1.1 extra").is_none());
        assert!(parse_callback("GET /callback?error=access_denied HTTP/1.1").unwrap().denied);
    }

    #[test]
    fn done_page_reflects_nothing() {
        // The static reply never contains request-derived data (no code/state/token echo).
        let bytes = response("200 OK");
        let body = String::from_utf8(bytes).unwrap();
        assert!(body.contains("close this tab"));
        assert!(!body.contains("code=") && !body.contains("state="));
    }
}
