//! Control-center HTTP client (LCC-30 step 2): read-only GETs of an agentic-stack control center's brain routes
//! (`/api/brain/overview`, `/health/history`, `/usage`, `/list/{kind}`), behind an auth seam.
//!
//! The credential is NOT here. `ControlCenterAuth` is what the client asks to put credentials on a request; the only
//! implementations in this change are test fakes, so this module stores no secret, signs in nowhere and has no way to
//! obtain one. (Which credential a control center takes, the owner's session or a read-only one, is the open
//! A1/A2 decision; either is one more implementation of the trait.)
//!
//! The network rules are `brain-client`'s: the origin is vetted by `netpolicy::validate_endpoint` (https, no userinfo,
//! no private or loopback address unless the brain opted in), DNS answers are re-vetted by the pinned resolver, redirects
//! are never followed, no proxy is used. Answers are capped in size and parsed into the shapes below; one that is not the
//! expected JSON is `Malformed`, never a zero.

use crate::error::BrainError;
use crate::netpolicy::validate_endpoint;
use crate::transport::safe_client;
use async_trait::async_trait;
use serde_json::{Map, Value};
use std::sync::Arc;
use std::time::Duration;
use url::Url;

pub const MAX_BODY: usize = 4 * 1024 * 1024;
pub const MAX_PAGE_LIMIT: u32 = 100;
pub const LIST_KINDS: &[&str] = &[
    "pages",
    "links",
    "timeline",
    "tags",
    "facts",
    "fact_entities",
];
pub const USAGE_WINDOWS: &[u32] = &[7, 28, 90];
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Why a dashboard call failed: fixed reason codes in the manner of LCC-29's `SignInFailure`. Each has one fixed message
/// (`message`); the server's body, its headers and the password are never part of one. The webview gets the code and keeps its
/// own copy of the messages, pinned to this table by `fixtures/dashboard/reason-codes.json`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CcError {
    /// The brain has no control-center URL.
    #[error("{}", message_of("not_configured"))]
    NotConfigured,
    /// No password for this control center in the keychain.
    #[error("{}", message_of("no_password"))]
    NoPassword,
    /// The login answered 401: the stored password is wrong. No retry until the password is changed.
    #[error("{}", message_of("bad_password"))]
    BadPassword,
    /// The login answered 429 (the server's failed-login limit).
    #[error("{}", message_of("rate_limited"))]
    RateLimited,
    /// A fresh login worked and the read was still refused with 401.
    #[error("{}", message_of("session_refused"))]
    SessionRefused,
    /// 403.
    #[error("{}", message_of("forbidden"))]
    Forbidden,
    /// 404, 405 or 501: this control center's release lacks the route.
    #[error("{}", message_of("route_missing"))]
    NotAvailable,
    /// 5xx.
    #[error("{}", message_of("server_error"))]
    Server(u16),
    /// The control center has no password set (the login answered 503).
    #[error("{}", message_of("server_not_set_up"))]
    LoginUnavailable,
    #[error("{}", message_of("timeout"))]
    Timeout,
    #[error("{}", message_of("unreachable"))]
    Offline,
    /// The certificate or the TLS handshake was refused.
    #[error("{}", message_of("tls"))]
    Tls,
    /// The answer is not what the route returns.
    #[error("{}", message_of("malformed"))]
    Malformed(&'static str),
    #[error("{}", message_of("too_large"))]
    TooLarge,
    /// A refused request or origin (policy, redirect, bad argument).
    #[error("{}", message_of("blocked"))]
    Blocked(&'static str),
}

/// Every reason code with its one fixed message. The webview's table must equal this (a test reads both).
pub const REASONS: &[(&str, &str)] = &[
    ("not_configured", "No control center is set for this brain."),
    (
        "no_password",
        "No control-center password is saved for this brain.",
    ),
    (
        "bad_password",
        "The control center refused the saved password. Set it again.",
    ),
    (
        "rate_limited",
        "The control center is limiting logins. Try again later.",
    ),
    (
        "session_refused",
        "The control center refused this session after a new login.",
    ),
    (
        "forbidden",
        "The control center refused this login for that page.",
    ),
    ("route_missing", "Not available on this control center."),
    ("server_error", "The control center reported an error."),
    (
        "server_not_set_up",
        "The control center has no password set yet.",
    ),
    ("timeout", "The control center did not answer in time."),
    ("unreachable", "The control center is unreachable."),
    (
        "tls",
        "The control center's certificate or TLS handshake was refused.",
    ),
    (
        "malformed",
        "The control center's answer was not understood.",
    ),
    ("too_large", "The control center's answer is too large."),
    ("blocked", "The request was not sent."),
    ("bad_input", "That value is not accepted."),
    (
        "storage_error",
        "The dashboard cache could not be read or written.",
    ),
];

pub fn message_of(code: &str) -> &'static str {
    REASONS
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, m)| *m)
        .unwrap_or("The read failed.")
}

impl CcError {
    /// The fixed reason code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotConfigured => "not_configured",
            Self::NoPassword => "no_password",
            Self::BadPassword => "bad_password",
            Self::RateLimited => "rate_limited",
            Self::SessionRefused => "session_refused",
            Self::Forbidden => "forbidden",
            Self::NotAvailable => "route_missing",
            Self::Server(_) => "server_error",
            Self::LoginUnavailable => "server_not_set_up",
            Self::Timeout => "timeout",
            Self::Offline => "unreachable",
            Self::Tls => "tls",
            Self::Malformed(_) => "malformed",
            Self::TooLarge => "too_large",
            Self::Blocked(_) => "blocked",
        }
    }

    /// Failures of the login itself (the page shows them as the refresh's reason, not as one section's).
    pub fn is_login_level(&self) -> bool {
        matches!(
            self,
            Self::NotConfigured
                | Self::NoPassword
                | Self::BadPassword
                | Self::RateLimited
                | Self::SessionRefused
                | Self::LoginUnavailable
                | Self::Tls
                | Self::Offline
                | Self::Timeout
        )
    }
}

/// Map a transport error to a reason, without its text (a URL or a header could be in it).
pub fn map_send_error(e: &reqwest::Error) -> CcError {
    if e.is_timeout() {
        return CcError::Timeout;
    }
    let mut chain = String::new();
    let mut cur: Option<&dyn std::error::Error> = Some(e);
    while let Some(c) = cur {
        chain.push_str(&c.to_string().to_ascii_lowercase());
        chain.push(' ');
        cur = c.source();
    }
    if [
        "certificate",
        "invalid peer",
        "handshake",
        "tls",
        "unknownissuer",
        "notvalidforname",
    ]
    .iter()
    .any(|k| chain.contains(k))
    {
        CcError::Tls
    } else {
        CcError::Offline
    }
}

/// The auth seam: what the client asks for request credentials.
#[async_trait]
pub trait ControlCenterAuth: Send + Sync {
    /// Put the credentials on this request (a header, a cookie). An error is "no credentials", not a guess.
    async fn authorize(
        &self,
        req: reqwest::RequestBuilder,
    ) -> Result<reqwest::RequestBuilder, CcError>;
    /// The control center answered 401. Return `true` if the credentials were renewed: the client then retries the
    /// request once. The default does not renew.
    async fn rejected(&self) -> bool {
        false
    }
    /// Why the newest login or renewal failed, if it did: the client reports it instead of a bare 401.
    fn last_failure(&self) -> Option<CcError> {
        None
    }
}

#[derive(Debug, Clone)]
pub struct CcConfig {
    /// The control center's origin, `https://host[:port]`. A setting, not a secret.
    pub origin: String,
    /// The brain's own opt-in for private and loopback addresses.
    pub allow_private_network: bool,
    pub timeout: Duration,
}

impl CcConfig {
    pub fn new(origin: &str) -> Self {
        Self {
            origin: origin.to_string(),
            allow_private_network: false,
            timeout: Duration::from_secs(30),
        }
    }
}

pub struct ControlCenterClient {
    base: Url,
    http: reqwest::Client,
    auth: Arc<dyn ControlCenterAuth>,
}

impl std::fmt::Debug for ControlCenterClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControlCenterClient")
            .field("origin", &self.base.as_str())
            .finish_non_exhaustive()
    }
}

/// One reading of the health history.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryRow {
    pub ts: i64,
    pub values: Vec<(String, f64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HealthHistory {
    pub days: u32,
    pub rows: Vec<HistoryRow>,
}

/// One page of a list, for display only (these rows are never cached).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ListPage {
    pub kind: String,
    pub rows: Vec<Map<String, Value>>,
    pub offset: u64,
    pub limit: u64,
    pub total: Option<u64>,
    pub next_offset: Option<u64>,
    pub brain_wide: bool,
    /// The control center's own note when its brain-wide read failed and it fell back to a window of pages.
    pub db_error: bool,
}

fn err(e: BrainError) -> CcError {
    match e {
        BrainError::EndpointBlocked(r) => CcError::Blocked(r),
        _ => CcError::Blocked("origin"),
    }
}

/// The origin as a URL: https (http only to a loopback or private address the brain opted into), no userinfo, an origin and
/// nothing else (no path, query or fragment).
pub fn validate_origin(cfg: &CcConfig) -> Result<Url, CcError> {
    let base = validate_endpoint(&cfg.origin, cfg.allow_private_network).map_err(err)?;
    if (base.path() != "/" && !base.path().is_empty())
        || base.query().is_some()
        || base.fragment().is_some()
    {
        return Err(CcError::Blocked("origin only"));
    }
    Ok(base)
}

/// The HTTP client every control-center request uses (`transport::safe_client`: pinned resolver, no redirects, no proxy).
pub fn build_http(cfg: &CcConfig) -> Result<reqwest::Client, CcError> {
    safe_client(cfg.allow_private_network, CONNECT_TIMEOUT, cfg.timeout).map_err(err)
}

impl ControlCenterClient {
    pub fn new(cfg: &CcConfig, auth: Arc<dyn ControlCenterAuth>) -> Result<Self, CcError> {
        let base = validate_origin(cfg)?;
        let http = build_http(cfg)?;
        Ok(Self { base, http, auth })
    }

    async fn get_json(&self, path: &str, query: &[(&str, String)]) -> Result<Value, CcError> {
        let mut url = self.base.join(path).map_err(|_| CcError::Blocked("path"))?;
        if !query.is_empty() {
            url.query_pairs_mut()
                .extend_pairs(query.iter().map(|(k, v)| (*k, v.as_str())));
        }
        let mut renewed = false;
        loop {
            let req = self
                .http
                .get(url.clone())
                .header("accept", "application/json");
            let req = self.auth.authorize(req).await?;
            let mut resp = req.send().await.map_err(|e| map_send_error(&e))?;
            let status = resp.status().as_u16();
            match status {
                200 => {}
                401 if !renewed && self.auth.rejected().await => {
                    renewed = true;
                    continue;
                }
                401 => return Err(self.auth.last_failure().unwrap_or(CcError::SessionRefused)),
                403 => return Err(CcError::Forbidden),
                404 | 405 | 501 => return Err(CcError::NotAvailable),
                300..=399 => return Err(CcError::Blocked("redirect")),
                500..=599 => return Err(CcError::Server(status)),
                _ => return Err(CcError::Malformed("status")),
            }
            if resp.content_length().is_some_and(|n| n as usize > MAX_BODY) {
                return Err(CcError::TooLarge);
            }
            let mut body: Vec<u8> = Vec::new();
            while let Some(chunk) = resp.chunk().await.map_err(|e| map_send_error(&e))? {
                if body.len() + chunk.len() > MAX_BODY {
                    return Err(CcError::TooLarge);
                }
                body.extend_from_slice(&chunk);
            }
            return serde_json::from_slice(&body).map_err(|_| CcError::Malformed("not JSON"));
        }
    }

    /// `GET /api/brain/overview`: the snapshot, as the control center sends it (an object with `sections`).
    /// `refresh` asks it to read again first (`?refresh=1`).
    pub async fn overview(&self, refresh: bool) -> Result<Value, CcError> {
        let q: Vec<(&str, String)> = if refresh {
            vec![("refresh", "1".into())]
        } else {
            vec![]
        };
        let v = self.get_json("/api/brain/overview", &q).await?;
        if !v.get("sections").is_some_and(Value::is_object) {
            return Err(CcError::Malformed("overview has no sections"));
        }
        Ok(v)
    }

    /// `GET /api/brain/health/history?days=N` (1..=90): readings oldest first.
    pub async fn health_history(&self, days: u32) -> Result<HealthHistory, CcError> {
        if !(1..=90).contains(&days) {
            return Err(CcError::Blocked("days"));
        }
        let v = self
            .get_json("/api/brain/health/history", &[("days", days.to_string())])
            .await?;
        let rows = v
            .get("rows")
            .and_then(Value::as_array)
            .ok_or(CcError::Malformed("history has no rows"))?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let o = r.as_object().ok_or(CcError::Malformed("history row"))?;
            let ts = o
                .get("at")
                .and_then(Value::as_str)
                .and_then(parse_iso_z)
                .ok_or(CcError::Malformed("history time"))?;
            let mut values: Vec<(String, f64)> = o
                .iter()
                .filter(|(k, _)| k.as_str() != "at")
                .filter_map(|(k, x)| x.as_f64().filter(|f| f.is_finite()).map(|f| (k.clone(), f)))
                .collect();
            values.sort_by(|a, b| a.0.cmp(&b.0));
            out.push(HistoryRow { ts, values });
        }
        Ok(HealthHistory { days, rows: out })
    }

    /// `GET /api/brain/usage?days=N` (7, 28 or 90): calls, reads and errors per token, as sent. A control center
    /// from before this route answers 404: `NotAvailable`.
    pub async fn usage(&self, days: u32) -> Result<Value, CcError> {
        if !USAGE_WINDOWS.contains(&days) {
            return Err(CcError::Blocked("days"));
        }
        let v = self
            .get_json("/api/brain/usage", &[("days", days.to_string())])
            .await?;
        if !v.get("tokens").is_some_and(Value::is_array)
            || !v.get("totals").is_some_and(Value::is_object)
        {
            return Err(CcError::Malformed("usage has no totals"));
        }
        Ok(v)
    }

    /// `GET /api/brain/list/{kind}?offset&limit`: one page (at most 100 rows).
    pub async fn list(&self, kind: &str, offset: u64, limit: u32) -> Result<ListPage, CcError> {
        if !LIST_KINDS.contains(&kind) {
            return Err(CcError::Blocked("kind"));
        }
        if limit == 0 || limit > MAX_PAGE_LIMIT || offset > 10_000_000 {
            return Err(CcError::Blocked("page"));
        }
        let v = self
            .get_json(
                &format!("/api/brain/list/{kind}"),
                &[("offset", offset.to_string()), ("limit", limit.to_string())],
            )
            .await?;
        let rows = v
            .get("rows")
            .and_then(Value::as_array)
            .ok_or(CcError::Malformed("list has no rows"))?;
        let rows = rows
            .iter()
            .take(MAX_PAGE_LIMIT as usize)
            .map(|r| {
                r.as_object()
                    .map(display_row)
                    .ok_or(CcError::Malformed("list row"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let n = |k: &str| v.get(k).and_then(Value::as_u64);
        Ok(ListPage {
            kind: kind.to_string(),
            rows,
            offset: n("offset").unwrap_or(offset),
            limit: n("limit").unwrap_or(limit as u64),
            total: n("total"),
            next_offset: n("next_offset"),
            brain_wide: v
                .get("brain_wide")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            db_error: v.get("db_error").is_some_and(|x| !x.is_null()),
        })
    }
}

/// A row for display: scalars only, strings cut to 300 characters, control characters dropped, lists of scalars kept.
fn display_row(o: &Map<String, Value>) -> Map<String, Value> {
    fn scalar(v: &Value) -> Option<Value> {
        match v {
            Value::String(s) => Some(Value::String(
                s.chars().filter(|c| !c.is_control()).take(300).collect(),
            )),
            Value::Number(_) | Value::Bool(_) => Some(v.clone()),
            _ => None,
        }
    }
    let mut out = Map::new();
    for (k, v) in o.iter().take(40) {
        let kept = match v {
            Value::Array(a) => Some(Value::Array(a.iter().take(20).filter_map(scalar).collect())),
            other => scalar(other),
        };
        if let Some(x) = kept {
            out.insert(k.clone(), x);
        }
    }
    out
}

/// `YYYY-MM-DDTHH:MM:SSZ` to Unix seconds (UTC); anything else is `None`.
pub fn parse_iso_z(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'Z'
    {
        return None;
    }
    let num = |a: usize, z: usize| -> Option<i64> {
        let t = &s[a..z];
        if t.bytes().all(|c| c.is_ascii_digit()) {
            t.parse().ok()
        } else {
            None
        }
    };
    let (y, mo, d, h, mi, se) = (
        num(0, 4)?,
        num(5, 7)?,
        num(8, 10)?,
        num(11, 13)?,
        num(14, 16)?,
        num(17, 19)?,
    );
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 || y < 1970
    {
        return None;
    }
    let yy = if mo <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + se)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_times() {
        assert_eq!(parse_iso_z("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_z("2026-11-23T12:30:05Z"), Some(1_795_437_005));
        assert_eq!(parse_iso_z("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        for bad in [
            "",
            "2026-11-23",
            "2026-11-23T12:30:05",
            "2026-13-01T00:00:00Z",
            "2026-11-23 12:30:05Z",
            "abcd-ef-ghTij:kl:mnZ",
        ] {
            assert_eq!(parse_iso_z(bad), None, "{bad}");
        }
    }
}
