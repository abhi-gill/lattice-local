//! Brokered HTTP (`plugin_http`, Obsidian `requestUrl`), 05-08. A thin broker over the already-
//! hardened `brain-client::netpolicy` (`validate_endpoint`, `PinnedResolver`, `build_http_client`,
//! `Policy::none`) plus a per-plugin host allow-list evaluated **deny > allow** against the token's
//! grants (D-05/D-06/D-07). This file never re-derives any SSRF/URL filter — it only calls netpolicy.
//!
//! Flow per hop:
//!   1. Resolve the token (D-05) and parse the wire `HttpReq`.
//!   2. Authorize the request host against the grants (`Resource::NetHost`, deny>allow). A host not on
//!      the plugin's granted `net.hosts` list => `Denied`.
//!   3. `validate_endpoint` vets scheme/userinfo/literal-IP class; the `PinnedResolver` inside the
//!      client re-vets the resolved addresses at connect time (DNS-rebinding defence). Loopback/private
//!      are reachable ONLY when the plugin explicitly granted that private/loopback host (the per-host
//!      opt-in, mirroring the brain's `allow_private_network` posture); metadata/link-local/multicast
//!      are never reachable.
//!   4. Because the client uses `Policy::none()`, a 3xx is returned to us; we follow it MANUALLY, and
//!      only to a host that is ALSO allow-listed and re-validated, dropping `Authorization` on any
//!      cross-origin hop so a redirect can never exfiltrate the bearer.
//!
//! The response is the locked wire `HttpResp { status, headers, body }` the TS `requestUrl` facade
//! consumes (it derives `text`/`json`/`arrayBuffer` from `body`). The body is size-capped.

use crate::grants::{Grants, Resource};
use crate::token::TokenTable;
use crate::PluginError;
use brain_client::netpolicy::{build_http_client, classify, origin_of, validate_endpoint};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, AUTHORIZATION, LOCATION};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::net::IpAddr;
use url::Url;

/// Hard ceiling on a brokered response body (defence against a hostile/huge response).
const MAX_BODY: usize = 10 * 1024 * 1024;
/// Maximum number of redirects we follow manually before giving up.
const MAX_REDIRECTS: usize = 5;

/// The wire request (camelCase, mirrors `HttpReq` in `src/commands/plugins.rs` + `src/ipc/plugins.ts`).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HttpReq {
    method: String,
    url: String,
    #[serde(default)]
    headers: Vec<(String, String)>,
    #[serde(default)]
    body: Option<String>,
}

/// The wire response (camelCase). `body` is the decoded text; the facade builds `text`/`json`/
/// `arrayBuffer` from it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct HttpResp {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

/// `plugin_http` broker entry. Identity is the per-activation token (D-05); the client is built via
/// `netpolicy::build_http_client`, which installs the ring provider, pins DNS through `PinnedResolver`
/// and disables automatic redirects.
pub async fn handle(table: &TokenTable, token: &str, req: &Value) -> Result<Value, PluginError> {
    // D-05: an unknown/revoked token resolves to nothing => deny (webview learns nothing).
    let act = table.by_token(token).ok_or(PluginError::Denied)?;
    fetch(&act.grants, req, |allow_private| {
        build_http_client(allow_private).map_err(|_| PluginError::Io("client".into()))
    })
    .await
}

/// Testable core: authorize + validate + send + manual-redirect, against already-resolved `grants`.
/// `make_client(allow_private)` yields the HTTP client for a hop (production => `build_http_client`;
/// tests inject a `PinnedResolver::with_lookup` client to exercise DNS rebinding deterministically).
pub async fn fetch<F>(grants: &Grants, req: &Value, make_client: F) -> Result<Value, PluginError>
where
    F: Fn(bool) -> Result<reqwest::Client, PluginError>,
{
    let req: HttpReq = serde_json::from_value(req.clone()).map_err(|_| PluginError::Invalid("req"))?;
    let method = reqwest::Method::from_bytes(req.method.to_ascii_uppercase().as_bytes())
        .map_err(|_| PluginError::Invalid("method"))?;

    let mut method = method;
    let mut current = req.url.clone();
    let mut headers = req.headers.clone();
    let mut body = req.body.clone();
    let mut budget = MAX_REDIRECTS;

    loop {
        // Parse to extract the request host for the allow-list check (validate_endpoint re-parses and
        // performs the full SSRF vetting below).
        let parsed = Url::parse(&current).map_err(|_| PluginError::Invalid("url"))?;
        let host = request_host(&parsed).ok_or(PluginError::Invalid("url"))?;

        // (2) Allow-list, deny>allow. A host not on the plugin's granted net.hosts => Denied.
        if !grants.permits(&Resource::NetHost { host: host.clone() }) {
            return Err(PluginError::Denied);
        }

        // (3) netpolicy vetting. The per-host opt-in decides whether private/loopback is reachable.
        let allow_private = host_opt_in(&host);
        let validated =
            validate_endpoint(&current, allow_private).map_err(|_| PluginError::Denied)?;

        // The client carries the PinnedResolver (connect-time re-vetting) and Policy::none.
        let client = make_client(allow_private)?;
        let mut request = client.request(method.clone(), validated.clone());
        request = request.headers(build_headers(&headers)?);
        if let Some(b) = &body {
            request = request.body(b.clone());
        }

        let resp = request.send().await.map_err(|_| PluginError::Io("send".into()))?;
        let status = resp.status();

        // (4) Manual redirect: follow only to an allow-listed + re-validated host; drop Authorization
        // across origins. If there is no Location we fall through and return the 3xx as the response.
        if status.is_redirection() {
            if let Some(loc) = resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()) {
                if budget == 0 {
                    return Err(PluginError::Io("too many redirects".into()));
                }
                budget -= 1;
                let next = validated.join(loc).map_err(|_| PluginError::Denied)?;
                // Cross-origin hop must not carry the bearer.
                #[cfg(not(feature = "neg_plugin_http_redirect"))]
                if origin_of(&validated) != origin_of(&next) {
                    headers.retain(|(k, _)| !k.eq_ignore_ascii_case(AUTHORIZATION.as_str()));
                }
                // NEGATIVE CONTROL (neg_plugin_http_redirect, plan 05-21): FORWARD Authorization across
                // origins (auth-preserving redirect follow) so the bearer leaks to the redirect target
                // (D-07). run-negative-controls.sh proves this makes
                // `tests/http.rs::auth_header_not_forwarded_cross_host` FAIL. OFF by default (audit P7).
                #[cfg(feature = "neg_plugin_http_redirect")]
                let _ = (origin_of(&validated), origin_of(&next), AUTHORIZATION.as_str());
                // 301/302/303 degrade to a bodyless GET (browser semantics); 307/308 preserve.
                if matches!(status.as_u16(), 301..=303) {
                    method = reqwest::Method::GET;
                    body = None;
                }
                current = next.into();
                continue;
            }
        }

        // Terminal response: collect headers, read the (capped) body, return the wire shape.
        let out_headers: Vec<(String, String)> = resp
            .headers()
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
            .collect();
        if let Some(len) = resp.content_length() {
            if len as usize > MAX_BODY {
                return Err(PluginError::Invalid("body too large"));
            }
        }
        let bytes = resp.bytes().await.map_err(|_| PluginError::Io("body".into()))?;
        if bytes.len() > MAX_BODY {
            return Err(PluginError::Invalid("body too large"));
        }
        let resp = HttpResp {
            status: status.as_u16(),
            headers: out_headers,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        };
        return serde_json::to_value(&resp).map_err(|_| PluginError::Invalid("encode"));
    }
}

/// The host used for the allow-list decision: lowercased, trailing dot and IPv6 brackets stripped so
/// it matches a `GrantRule::NetHost { host }` written as `127.0.0.1` / `::1` / `example.com`.
fn request_host(url: &Url) -> Option<String> {
    let h = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    let h = h.trim_start_matches('[').trim_end_matches(']');
    if h.is_empty() {
        None
    } else {
        Some(h.to_string())
    }
}

/// Whether reaching this host counts as an explicit per-plugin opt-in for a private/loopback class.
/// Granting a localhost name or a literal loopback/private/CGNAT IP IS the owner's opt-in for that
/// host; a public name never opts in (so a public name that rebinds to a private address is refused
/// at connect time). Metadata/link-local/multicast are always-blocked regardless and never opt in.
fn host_opt_in(host: &str) -> bool {
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(ip) => classify(ip).needs_opt_in(),
        Err(_) => false,
    }
}

/// Build a `HeaderMap` from the wire header pairs. An invalid name/value is rejected (never silently
/// dropped) so a plugin cannot smuggle a malformed header past the broker.
fn build_headers(pairs: &[(String, String)]) -> Result<HeaderMap, PluginError> {
    let mut map = HeaderMap::with_capacity(pairs.len());
    for (k, v) in pairs {
        let name = HeaderName::from_bytes(k.as_bytes()).map_err(|_| PluginError::Invalid("header"))?;
        let value = HeaderValue::from_str(v).map_err(|_| PluginError::Invalid("header"))?;
        map.append(name, value);
    }
    Ok(map)
}
