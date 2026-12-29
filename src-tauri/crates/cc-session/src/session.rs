//! The A1 `ControlCenterAuth`: log in with the owner password, keep the cookie in memory.
//!
//! What agentic-stack's control center expects (read from `services/control-center/app/main.py` and `auth.py` at v0.15.0):
//! `POST /api/login` with a JSON body `{"password": "..."}`; `200 {"ok": true}` and a `Set-Cookie: cc_session=<payload>.<sig>;
//! Max-Age=43200; HttpOnly; SameSite=Strict` (12 h); `401` for a wrong password; `429` when the address has had 5 failed logins in 15
//! minutes; `503` when no password is set on the server. Reads send the cookie back; GETs need no other header.
//!
//! Rules kept here:
//! - the cookie lives only in `SessionAuth`'s memory (a `SecretString`, zeroized when dropped): never written, never returned, never in
//!   an error or a log line; the header that carries it is marked sensitive;
//! - a new login only when there is no usable cookie, or after a read got 401 (`rejected`, which the client calls at most once per
//!   request);
//! - a refused password (401) stops all logins until the password is changed: the next call fails with `bad_password` and sends nothing;
//! - a 429 stops logins for the server's 15 minute window, the same way;
//! - the only POST this crate can make is the login, to `/api/login`.

use async_trait::async_trait;
use brain_client::cc_client::{
    build_http, map_send_error, validate_origin, CcConfig, CcError, ControlCenterAuth,
};
use reqwest::header::HeaderValue;
use secrets::{ExposeSecret, SecretKey, SecretStore, SecretString};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use url::Url;

pub const COOKIE_NAME: &str = "cc_session";
/// The server's cookie lifetime and failed-login window.
pub const SESSION_TTL_S: i64 = 12 * 3600;
pub const RATE_WINDOW_S: i64 = 15 * 60;
/// A cookie is renewed this long before it expires.
const MARGIN_S: i64 = 60;
const MAX_COOKIE_LEN: usize = 4096;
/// A read refused this soon after a login is not answered with another login: the server just issued this cookie and still refuses
/// it, so a second login cannot help (and each one counts toward the server's limits).
const FRESH_S: i64 = 10;
const PASSWORD_KIND: &str = "ccpass";

/// The keychain key of a brain's control-center password: its own kind, the brain id as the account.
pub fn password_key(brain_id: &str) -> Result<SecretKey, CcError> {
    SecretKey::new(PASSWORD_KIND, brain_id).map_err(|_| CcError::Blocked("brain id"))
}

fn digest(pw: &SecretString) -> [u8; 32] {
    Sha256::digest(pw.expose_secret().as_bytes()).into()
}

#[derive(Default)]
struct State {
    cookie: Option<(SecretString, i64)>,
    logged_in_at: i64,
    /// Hash of the password the server refused: no login with the same password again.
    refused: Option<[u8; 32]>,
    blocked_until: i64,
    last_failure: Option<CcError>,
}

pub struct SessionAuth {
    base: Url,
    http: reqwest::Client,
    store: Arc<dyn SecretStore>,
    key: SecretKey,
    now: Arc<dyn Fn() -> i64 + Send + Sync>,
    state: Mutex<State>,
}

impl std::fmt::Debug for SessionAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionAuth")
            .field("origin", &self.base.as_str())
            .finish_non_exhaustive()
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl SessionAuth {
    pub fn new(
        cfg: &CcConfig,
        brain_id: &str,
        store: Arc<dyn SecretStore>,
    ) -> Result<Self, CcError> {
        Self::with_clock(cfg, brain_id, store, Arc::new(unix_now))
    }

    /// The clock is injected so a test can move past the 12 h and the rate-limit window.
    pub fn with_clock(
        cfg: &CcConfig,
        brain_id: &str,
        store: Arc<dyn SecretStore>,
        now: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) -> Result<Self, CcError> {
        let base = validate_origin(cfg)?;
        Ok(Self {
            base,
            http: build_http(cfg)?,
            store,
            key: password_key(brain_id)?,
            now,
            state: Mutex::new(State::default()),
        })
    }

    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Forget the session and the refusal: the password or the origin changed.
    pub fn reset(&self) {
        *self.st() = State::default();
    }

    /// Whether a usable cookie is held now (a boolean for the status; the cookie itself is never exposed).
    pub fn signed_in(&self) -> bool {
        let now = (self.now)();
        self.st()
            .cookie
            .as_ref()
            .is_some_and(|(_, exp)| *exp - MARGIN_S > now)
    }

    /// Why logins are stopped, if they are, without trying one.
    pub fn blocked(&self) -> Option<CcError> {
        let now = (self.now)();
        let st = self.st();
        if now < st.blocked_until {
            return Some(CcError::RateLimited);
        }
        let pw = self.store.get(&self.key).ok().flatten()?;
        (st.refused == Some(digest(&pw))).then_some(CcError::BadPassword)
    }

    async fn login(&self) -> Result<(), CcError> {
        let now = (self.now)();
        let pw = match self.store.get(&self.key) {
            Ok(Some(p)) => p,
            Ok(None) => return Err(CcError::NoPassword),
            Err(_) => return Err(CcError::NoPassword),
        };
        {
            let st = self.st();
            if now < st.blocked_until {
                return Err(CcError::RateLimited);
            }
            if st.refused == Some(digest(&pw)) {
                return Err(CcError::BadPassword);
            }
        }
        let url = self
            .base
            .join("/api/login")
            .map_err(|_| CcError::Blocked("path"))?;
        let body = serde_json::json!({ "password": pw.expose_secret() });
        let resp = self
            .http
            .post(url)
            .header("x-control-center", "1")
            .json(&body)
            .send()
            .await
            .map_err(|e| map_send_error(&e))?;
        drop(body);
        match resp.status().as_u16() {
            200 => {
                let cookie = parse_cookie(resp.headers().get_all("set-cookie").iter())
                    .ok_or(CcError::Malformed("login cookie"))?;
                let ttl = cookie
                    .1
                    .map(|m| m.clamp(60, SESSION_TTL_S))
                    .unwrap_or(SESSION_TTL_S);
                let mut st = self.st();
                st.cookie = Some((cookie.0, now + ttl));
                st.logged_in_at = now;
                st.refused = None;
                st.last_failure = None;
                Ok(())
            }
            401 => {
                let mut st = self.st();
                st.cookie = None;
                st.refused = Some(digest(&pw));
                Err(CcError::BadPassword)
            }
            429 => {
                let mut st = self.st();
                st.cookie = None;
                st.blocked_until = now + RATE_WINDOW_S;
                Err(CcError::RateLimited)
            }
            503 => Err(CcError::LoginUnavailable),
            s if (500..600).contains(&s) => Err(CcError::Server(s)),
            s if (300..400).contains(&s) => Err(CcError::Blocked("redirect")),
            _ => Err(CcError::Malformed("login status")),
        }
    }

    fn remember(&self, r: Result<(), CcError>) -> Result<(), CcError> {
        self.st().last_failure = r.clone().err();
        r
    }
}

/// `cc_session=<value>` out of the `Set-Cookie` headers, with its `Max-Age` if it has one. The value must be printable ASCII with no
/// whitespace, `;` or `,`.
fn parse_cookie<'a>(
    headers: impl Iterator<Item = &'a HeaderValue>,
) -> Option<(SecretString, Option<i64>)> {
    for h in headers {
        let line = h.to_str().ok()?;
        let mut parts = line.split(';').map(str::trim);
        let first = parts.next()?;
        let Some(value) = first.strip_prefix(&format!("{COOKIE_NAME}=")) else {
            continue;
        };
        if value.is_empty()
            || value.len() > MAX_COOKIE_LEN
            || !value
                .bytes()
                .all(|b| (0x21..=0x7e).contains(&b) && b != b',')
        {
            return None;
        }
        let max_age = parts
            .find_map(|p| {
                p.strip_prefix("Max-Age=")
                    .or_else(|| p.strip_prefix("max-age="))
            })
            .and_then(|v| v.parse::<i64>().ok());
        return Some((SecretString::from(value.to_string()), max_age));
    }
    None
}

#[async_trait]
impl ControlCenterAuth for SessionAuth {
    async fn authorize(
        &self,
        req: reqwest::RequestBuilder,
    ) -> Result<reqwest::RequestBuilder, CcError> {
        let now = (self.now)();
        if self
            .st()
            .cookie
            .as_ref()
            .is_none_or(|(_, exp)| *exp - MARGIN_S <= now)
        {
            let r = self.login().await;
            self.remember(r)?;
        }
        let st = self.st();
        let (cookie, _) = st.cookie.as_ref().ok_or(CcError::SessionRefused)?;
        let mut v = HeaderValue::from_str(&format!("{COOKIE_NAME}={}", cookie.expose_secret()))
            .map_err(|_| CcError::Malformed("cookie"))?;
        v.set_sensitive(true);
        Ok(req.header("cookie", v))
    }

    async fn rejected(&self) -> bool {
        let now = (self.now)();
        {
            let mut st = self.st();
            if st.cookie.is_some() && now - st.logged_in_at < FRESH_S {
                st.last_failure = Some(CcError::SessionRefused);
                return false;
            }
            st.cookie = None;
        }
        let r = self.login().await;
        self.remember(r).is_ok()
    }

    fn last_failure(&self) -> Option<CcError> {
        self.st().last_failure.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hv(s: &str) -> HeaderValue {
        HeaderValue::from_str(s).unwrap()
    }

    #[test]
    fn the_cookie_is_read_from_set_cookie() {
        let h = [
            hv("other=1; Path=/"),
            hv("cc_session=abc.def-123_; Max-Age=43200; HttpOnly; SameSite=Strict; Path=/"),
        ];
        let (c, age) = parse_cookie(h.iter()).unwrap();
        assert_eq!(c.expose_secret(), "abc.def-123_");
        assert_eq!(age, Some(43200));
        let (_, none) = parse_cookie([hv("cc_session=x")].iter()).unwrap();
        assert_eq!(none, None);
    }

    #[test]
    fn a_bad_cookie_is_refused() {
        for bad in [
            "cc_session=",
            "cc_session=a b",
            "cc_session=a,b",
            "cc_session=\u{7f}",
            "nothing=1",
        ] {
            if let Ok(h) = HeaderValue::from_str(bad) {
                assert!(parse_cookie([h].iter()).is_none(), "{bad}");
            }
        }
        let long = format!("cc_session={}", "a".repeat(MAX_COOKIE_LEN + 1));
        assert!(parse_cookie([hv(&long)].iter()).is_none());
    }
}
