//! Unauthenticated public information about a brain's server (`brain_public_info`).
//!
//! Two plain GETs against the endpoint's ORIGIN: `/health` and
//! `/.well-known/oauth-protected-resource`. No credential of any kind is attached: the client is
//! the shared safe recipe from `transport` (no default headers, no redirects, pinned DNS with the
//! brain's own address policy, no proxy) with short timeouts, and the requests carry nothing but
//! an `Accept` header. Bodies are capped at 16 KB and parsed leniently; a failed probe is reported
//! in `error`, never as a command failure. Response content is never logged.

use crate::config::{BrainConfig, Transport};
use crate::error::BrainError;
use crate::netpolicy::validate_endpoint;
use crate::session::scrub_text;
use crate::transport::safe_client;
use crate::types::{BrainPublicInfo, PublicHealth};
use serde_json::Value;
use std::fmt;
use std::time::Duration;
use url::Url;

pub const PUBLIC_TIMEOUT: Duration = Duration::from_secs(8);
pub const MAX_PUBLIC_BODY: usize = 16 * 1024;
const MAX_FIELD_CHARS: usize = 128;
const MAX_URL_CHARS: usize = 512;
const MAX_AUTH_SERVERS: usize = 16;
const MAX_SCOPES: usize = 64;

/// `scheme://host[:port]` of the endpoint (default port omitted), as the probe base.
pub fn origin_base(url: &Url) -> String {
    url.origin().ascii_serialization()
}

/// The two probe URLs for a configured endpoint, after the same endpoint policy a connect uses.
pub fn public_urls(endpoint: &str, allow_private: bool) -> Result<(String, String), BrainError> {
    let url = validate_endpoint(endpoint, allow_private)?;
    let o = origin_base(&url);
    Ok((format!("{o}/health"), format!("{o}/.well-known/oauth-protected-resource")))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    Status(u16),
    TooLarge,
    Unreachable,
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Status(c) => write!(f, "HTTP {c}"),
            Self::TooLarge => f.write_str("response too large"),
            Self::Unreachable => f.write_str("unreachable"),
        }
    }
}

/// Appends `chunk` to `buf` unless that would pass `cap`.
pub fn push_capped(buf: &mut Vec<u8>, chunk: &[u8], cap: usize) -> Result<(), FetchError> {
    if buf.len() + chunk.len() > cap {
        return Err(FetchError::TooLarge);
    }
    buf.extend_from_slice(chunk);
    Ok(())
}

/// One GET whose body is read only up to `MAX_PUBLIC_BODY` bytes. Non-2xx (redirects included,
/// they are never followed) is a `Status` error.
async fn get_capped(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, FetchError> {
    let mut resp = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| FetchError::Unreachable)?;
    let status = resp.status();
    if !status.is_success() {
        return Err(FetchError::Status(status.as_u16()));
    }
    if resp.content_length().is_some_and(|n| n > MAX_PUBLIC_BODY as u64) {
        return Err(FetchError::TooLarge);
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| FetchError::Unreachable)? {
        push_capped(&mut buf, &chunk, MAX_PUBLIC_BODY)?;
    }
    Ok(buf)
}

fn field(v: &Value, max: usize) -> Option<String> {
    let s = match v {
        Value::String(s) => scrub_text(s, max, false),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Lenient `/health` parse: any JSON object. `status` falls back to an `ok` flag, then "unknown".
pub fn parse_health(body: &[u8]) -> Option<PublicHealth> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let o = v.as_object()?;
    let status = o
        .get("status")
        .and_then(|s| field(s, MAX_FIELD_CHARS))
        .or_else(|| o.get("ok").and_then(Value::as_bool).map(|ok| if ok { "ok" } else { "error" }.to_string()))
        .unwrap_or_else(|| "unknown".to_string());
    Some(PublicHealth {
        status,
        version: o.get("version").and_then(|s| field(s, MAX_FIELD_CHARS)),
        engine: o.get("engine").and_then(|s| field(s, MAX_FIELD_CHARS)),
    })
}

fn strings(v: Option<&Value>, max_items: usize, max_chars: usize) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(|s| scrub_text(s, max_chars, false)).filter(|s| !s.trim().is_empty()).take(max_items).collect())
        .unwrap_or_default()
}

/// Lenient RFC 9728 protected-resource metadata parse: (authorization servers, scopes).
pub fn parse_resource_metadata(body: &[u8]) -> Option<(Vec<String>, Vec<String>)> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let o = v.as_object()?;
    Some((
        strings(o.get("authorization_servers"), MAX_AUTH_SERVERS, MAX_URL_CHARS),
        strings(o.get("scopes_supported"), MAX_SCOPES, MAX_FIELD_CHARS),
    ))
}

/// Probes the brain's public endpoints. Errs only for a brain without a network endpoint (stdio);
/// every network or parse problem lands in `error`.
pub async fn public_info(cfg: &BrainConfig) -> Result<BrainPublicInfo, BrainError> {
    if cfg.transport == Transport::Stdio {
        return Err(BrainError::Invalid("not an http brain"));
    }
    let mut info = BrainPublicInfo {
        endpoint: cfg.endpoint.clone(),
        health: None,
        auth_servers: vec![],
        scopes_supported: vec![],
        error: None,
    };
    let (health_url, prm_url) = match public_urls(&cfg.endpoint, cfg.allow_private_network) {
        Ok(u) => u,
        Err(e) => {
            info.error = Some(e.to_string());
            return Ok(info);
        }
    };
    let client = safe_client(cfg.allow_private_network, PUBLIC_TIMEOUT, PUBLIC_TIMEOUT)?;
    let (health, prm) = tokio::join!(get_capped(&client, &health_url), get_capped(&client, &prm_url));
    let mut errors: Vec<String> = vec![];
    match health {
        Ok(b) => match parse_health(&b) {
            Some(h) => info.health = Some(h),
            None => errors.push("health: unexpected response".into()),
        },
        Err(e) => errors.push(format!("health: {e}")),
    }
    match prm {
        Ok(b) => match parse_resource_metadata(&b) {
            Some((servers, scopes)) => {
                info.auth_servers = servers;
                info.scopes_supported = scopes;
            }
            None => errors.push("resource metadata: unexpected response".into()),
        },
        // No metadata document simply means the server does not advertise OAuth.
        Err(FetchError::Status(404)) => {}
        Err(e) => errors.push(format!("resource metadata: {e}")),
    }
    if !errors.is_empty() {
        info.error = Some(errors.join("; "));
    }
    tracing::debug!(ok = info.error.is_none(), "public info probed");
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_use_the_origin_only() {
        let (h, p) = public_urls("https://brain.example.com/mcp?x=1#f", false).unwrap();
        assert_eq!(h, "https://brain.example.com/health");
        assert_eq!(p, "https://brain.example.com/.well-known/oauth-protected-resource");
        let (h, _) = public_urls("https://Example.COM:8443/a/b/mcp", false).unwrap();
        assert_eq!(h, "https://example.com:8443/health");
        let (h, _) = public_urls("https://example.com:443/mcp", false).unwrap();
        assert_eq!(h, "https://example.com/health");
        let (h, _) = public_urls("http://127.0.0.1:7777/mcp", true).unwrap();
        assert_eq!(h, "http://127.0.0.1:7777/health");
        let (h, _) = public_urls("http://[::1]:7777/mcp", true).unwrap();
        assert_eq!(h, "http://[::1]:7777/health");
    }

    #[test]
    fn urls_apply_the_endpoint_policy() {
        assert!(public_urls("http://127.0.0.1:7777/mcp", false).is_err());
        assert!(public_urls("http://example.com/mcp", true).is_err());
        assert!(public_urls("https://169.254.169.254/", true).is_err());
        assert!(public_urls("https://u:p@example.com/", false).is_err());
        assert!(public_urls("stdio:local", false).is_err());
    }

    #[test]
    fn health_parse_real_and_lenient() {
        let h = parse_health(br#"{"status":"ok","version":"0.60.37.0","engine":"postgres"}"#).unwrap();
        assert_eq!(h, PublicHealth { status: "ok".into(), version: Some("0.60.37.0".into()), engine: Some("postgres".into()) });
        let h = parse_health(br#"{"ok":true,"version":3,"extra":{"x":1}}"#).unwrap();
        assert_eq!((h.status.as_str(), h.version.as_deref(), h.engine), ("ok", Some("3"), None));
        assert_eq!(parse_health(b"{}").unwrap().status, "unknown");
        let h = parse_health("{\"status\":\"o\u{202E}k\",\"engine\":\"\"}".as_bytes()).unwrap();
        assert_eq!((h.status.as_str(), h.engine), ("ok", None));
        let long = format!("{{\"status\":\"{}\"}}", "s".repeat(1000));
        assert_eq!(parse_health(long.as_bytes()).unwrap().status.len(), MAX_FIELD_CHARS);
        for bad in [&b"not json"[..], b"[1,2]", b"\"ok\"", b""] {
            assert!(parse_health(bad).is_none());
        }
    }

    #[test]
    fn resource_metadata_parse() {
        let body = br#"{"resource":"https://brain.example.com/mcp","authorization_servers":["https://brain.example.com/"],"scopes_supported":["admin","read",7,""]}"#;
        let (servers, scopes) = parse_resource_metadata(body).unwrap();
        assert_eq!(servers, ["https://brain.example.com/"]);
        assert_eq!(scopes, ["admin", "read"]);
        let (servers, scopes) = parse_resource_metadata(b"{}").unwrap();
        assert!(servers.is_empty() && scopes.is_empty());
        let many = serde_json::json!({"scopes_supported": (0..200).map(|i| format!("s{i}")).collect::<Vec<_>>()});
        assert_eq!(parse_resource_metadata(many.to_string().as_bytes()).unwrap().1.len(), MAX_SCOPES);
        assert!(parse_resource_metadata(b"<html>").is_none());
    }

    #[test]
    fn body_cap() {
        let mut buf = vec![];
        push_capped(&mut buf, &[0; 10_000], MAX_PUBLIC_BODY).unwrap();
        push_capped(&mut buf, &[0; 6_384], MAX_PUBLIC_BODY).unwrap();
        assert_eq!(buf.len(), MAX_PUBLIC_BODY);
        assert_eq!(push_capped(&mut buf, &[0], MAX_PUBLIC_BODY), Err(FetchError::TooLarge));
        assert_eq!(buf.len(), MAX_PUBLIC_BODY);
    }

    #[test]
    fn fetch_error_text() {
        assert_eq!(FetchError::Status(503).to_string(), "HTTP 503");
        assert_eq!(FetchError::TooLarge.to_string(), "response too large");
        assert_eq!(FetchError::Unreachable.to_string(), "unreachable");
    }
}
