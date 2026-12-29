//! LCC-30 A1: login with the owner password, the in-memory cookie, re-login, read-only calls, reason codes, and that no password
//! or cookie reaches the cache, the settings, a return value or an error. Against a fake control center that behaves like
//! agentic-stack's (`POST /api/login` {"password"} -> `Set-Cookie: cc_session=...; Max-Age=43200`, 401 wrong, 429 limit, 503 unset).

use axum::{extract::State, http::StatusCode, response::IntoResponse, Router};
use brain_client::id::BrainId;
use cc_session::service::BrainCtx;
use cc_session::{DashError, DashboardService, SettingsStore};
use secrets::{ExposeSecret, MemoryStore, SecretStore, SecretString};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PASSWORD: &str = "owner-PASSWORD-canary-0123456789";
const PASSWORD2: &str = "another-PASSWORD-canary-9876543210";
const T0: i64 = 1_795_437_005;

#[derive(Clone, Copy, PartialEq)]
enum Login {
    Normal,
    Wrong,
    Limit,
    Unset,
    Hang,
}

struct Srv {
    password: String,
    login: Login,
    valid: HashSet<String>,
    seq: u32,
    reqs: Vec<(String, String, Option<String>, Option<String>)>, // method, path, cookie header, body
    routes: HashMap<String, (u16, Value)>,
    max_age: Option<i64>,
    force_401: bool,
}

type Shared = Arc<Mutex<Srv>>;

fn respond(
    s: &Shared,
    req: (String, String, Option<String>, String),
) -> Option<axum::response::Response> {
    // None means: hang (the caller sleeps, without the lock)
    let (method, path, cookie, body_s) = req;
    let mut g = s.lock().unwrap();
    g.reqs.push((
        method.clone(),
        path.clone(),
        cookie.clone(),
        (!body_s.is_empty()).then(|| body_s.clone()),
    ));
    if method == "POST" && path == "/api/login" {
        let given = serde_json::from_str::<Value>(&body_s)
            .ok()
            .and_then(|v| v["password"].as_str().map(String::from));
        match g.login {
            Login::Unset => return Some(StatusCode::SERVICE_UNAVAILABLE.into_response()),
            Login::Limit => return Some(StatusCode::TOO_MANY_REQUESTS.into_response()),
            Login::Hang => return None,
            Login::Wrong => return Some(StatusCode::UNAUTHORIZED.into_response()),
            Login::Normal => {}
        }
        if given.as_deref() != Some(g.password.as_str()) {
            return Some(StatusCode::UNAUTHORIZED.into_response());
        }
        g.seq += 1;
        let value = format!("COOKIECANARY{}.sig", g.seq);
        g.valid.insert(value.clone());
        let age = g
            .max_age
            .map(|a| format!("; Max-Age={a}"))
            .unwrap_or_default();
        return Some(
            axum::response::Response::builder()
                .status(200)
                .header(
                    "set-cookie",
                    format!("cc_session={value}{age}; HttpOnly; SameSite=Strict; Path=/"),
                )
                .header("content-type", "application/json")
                .body(axum::body::Body::from("{\"ok\":true}"))
                .unwrap(),
        );
    }
    let ok = !g.force_401
        && cookie
            .as_deref()
            .and_then(|c| c.strip_prefix("cc_session="))
            .is_some_and(|v| g.valid.contains(v));
    if !ok {
        return Some(StatusCode::UNAUTHORIZED.into_response());
    }
    Some(match g.routes.get(&path) {
        None => StatusCode::NOT_FOUND.into_response(),
        Some((code, v)) => axum::response::Response::builder()
            .status(*code)
            .header("content-type", "application/json")
            .body(axum::body::Body::from(v.to_string()))
            .unwrap(),
    })
}

async fn handler(State(s): State<Shared>, req: axum::extract::Request) -> axum::response::Response {
    let method = req.method().to_string();
    let path = req.uri().path().to_string();
    let cookie = req
        .headers()
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let body = axum::body::to_bytes(req.into_body(), 1 << 20)
        .await
        .unwrap();
    let body_s = String::from_utf8_lossy(&body).to_string();
    match respond(&s, (method, path, cookie, body_s)) {
        Some(r) => r,
        None => {
            tokio::time::sleep(Duration::from_secs(5)).await;
            StatusCode::OK.into_response()
        }
    }
}

struct Fake {
    url: String,
    s: Shared,
    _t: tokio::task::JoinHandle<()>,
}

impl Fake {
    async fn start() -> Self {
        let mut routes = HashMap::new();
        routes.insert(
            "/api/brain/overview".to_string(),
            (200, json!({"identity": {"version": "0.60.619.0"}, "snapshot": {"status": "ok"},
                          "sections": {"pages": {"state": "ok", "count": 12, "data": {"total": 12, "body": "PAGE-TEXT-CANARY"}}}})),
        );
        routes.insert(
            "/api/brain/health/history".to_string(),
            (200, json!({"rows": [{"at": "2026-11-22T00:00:00Z", "brain_score": 80}, {"at": "2026-11-23T00:00:00Z", "brain_score": 88}]})),
        );
        routes.insert(
            "/api/brain/usage".to_string(),
            (200, json!({"status": "ok", "totals": {"calls": 5, "reads": 4, "errors": 0}, "tokens": [{"token_name": "asks", "calls": 5}]})),
        );
        routes.insert(
            "/api/brain/list/pages".to_string(),
            (200, json!({"rows": [{"slug": "a", "title": "A"}], "offset": 0, "limit": 50, "total": 1, "next_offset": null, "brain_wide": true})),
        );
        let s = Arc::new(Mutex::new(Srv {
            password: PASSWORD.into(),
            login: Login::Normal,
            valid: HashSet::new(),
            seq: 0,
            reqs: vec![],
            routes,
            max_age: Some(43200),
            force_401: false,
        }));
        let app = Router::new().fallback(handler).with_state(s.clone());
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let t = tokio::spawn(async move {
            let _ = axum::serve(l, app).await;
        });
        Self { url, s, _t: t }
    }
    fn logins(&self) -> usize {
        self.s
            .lock()
            .unwrap()
            .reqs
            .iter()
            .filter(|r| r.0 == "POST" && r.1 == "/api/login")
            .count()
    }
    fn reqs(&self) -> Vec<(String, String, Option<String>, Option<String>)> {
        self.s.lock().unwrap().reqs.clone()
    }
}

#[derive(Default)]
struct Settings(Mutex<HashMap<String, String>>);
impl SettingsStore for Settings {
    fn get(&self, k: &str) -> Option<String> {
        self.0.lock().unwrap().get(k).cloned()
    }
    fn set(&self, k: &str, v: &str) -> Result<(), cc_session::SettingsError> {
        self.0.lock().unwrap().insert(k.into(), v.into());
        Ok(())
    }
}

struct Rig {
    fake: Fake,
    svc: DashboardService,
    ctx: BrainCtx,
    clock: Arc<AtomicI64>,
    mem: Arc<MemoryStore>,
    settings: Arc<Settings>,
    dir: tempfile::TempDir,
}

impl Rig {
    /// A configured brain with the password saved.
    async fn new() -> Self {
        let r = Self::bare().await;
        r.svc.set_url(&r.ctx, &r.fake.url).unwrap();
        r.svc
            .set_password(&r.ctx, SecretString::from(PASSWORD.to_string()))
            .unwrap();
        r
    }

    async fn bare() -> Self {
        let fake = Fake::start().await;
        let dir = tempfile::tempdir().unwrap();
        let mem = Arc::new(MemoryStore::new());
        let settings = Arc::new(Settings::default());
        let clock = Arc::new(AtomicI64::new(T0));
        let c = clock.clone();
        let svc = DashboardService::with_clock(
            dir.path().to_path_buf(),
            settings.clone(),
            mem.clone(),
            Arc::new(move || c.load(Ordering::SeqCst)),
            Duration::from_millis(800),
        );
        let ctx = BrainCtx {
            id: BrainId::parse("b1").unwrap(),
            endpoint_fp: "fp".into(),
            allow_private: true,
        };
        Self {
            fake,
            svc,
            ctx,
            clock,
            mem,
            settings,
            dir,
        }
    }

    fn advance(&self, s: i64) {
        self.clock.fetch_add(s, Ordering::SeqCst);
    }
}

fn code<T: std::fmt::Debug>(r: Result<T, DashError>) -> &'static str {
    r.unwrap_err().code
}

#[tokio::test]
async fn login_posts_the_password_once_then_reads_carry_only_the_cookie() {
    let r = Rig::new().await;
    let snap = r.svc.refresh(&r.ctx).await.unwrap();
    assert!(snap
        .sections
        .iter()
        .any(|s| s.name == "sec.pages" && s.value.is_some()));
    let reqs = r.fake.reqs();
    assert_eq!(
        (reqs[0].0.as_str(), reqs[0].1.as_str()),
        ("POST", "/api/login")
    );
    assert_eq!(
        reqs[0].3.as_deref(),
        Some(format!("{{\"password\":\"{PASSWORD}\"}}").as_str())
    );
    assert!(reqs[0].2.is_none(), "no cookie on the login");
    let rest = &reqs[1..];
    assert_eq!(rest.len(), 5, "overview, history, usage x3");
    assert!(
        rest.iter().all(|q| q.0 == "GET" && q.3.is_none()),
        "after the login only GETs, with no body"
    );
    assert!(rest.iter().all(|q| q
        .2
        .as_deref()
        .is_some_and(|c| c.starts_with("cc_session=COOKIECANARY1"))));
    assert!(
        rest.iter()
            .all(|q| !q.1.contains(PASSWORD) && !q.1.contains("COOKIECANARY")),
        "never in a URL"
    );
    assert!(
        rest.iter()
            .all(|q| q.2.as_deref().is_none_or(|c| !c.contains(PASSWORD))),
        "the password is not the cookie"
    );
}

#[tokio::test]
async fn the_cookie_is_reused_until_it_expires_then_one_new_login() {
    let r = Rig::new().await;
    r.svc.refresh(&r.ctx).await.unwrap();
    r.svc.refresh(&r.ctx).await.unwrap();
    r.svc.list(&r.ctx, "pages", 0).await.unwrap();
    assert_eq!(r.fake.logins(), 1);
    assert!(r.svc.status(&r.ctx).signed_in);
    r.advance(12 * 3600 - 61);
    assert!(
        r.svc.status(&r.ctx).signed_in,
        "still good a minute before expiry"
    );
    r.advance(2);
    assert!(!r.svc.status(&r.ctx).signed_in, "renewed before it expires");
    r.svc.refresh(&r.ctx).await.unwrap();
    assert_eq!(r.fake.logins(), 2);
    let last = r
        .fake
        .reqs()
        .into_iter()
        .rev()
        .find(|q| q.1 == "/api/brain/overview")
        .unwrap();
    assert!(
        last.2.unwrap().contains("COOKIECANARY2"),
        "the new cookie is used"
    );
}

#[tokio::test]
async fn a_shorter_max_age_is_honoured_and_a_longer_one_is_capped_at_12_hours() {
    let r = Rig::new().await;
    r.fake.s.lock().unwrap().max_age = Some(600);
    r.svc.refresh(&r.ctx).await.unwrap();
    r.advance(541);
    assert!(!r.svc.status(&r.ctx).signed_in);
    r.fake.s.lock().unwrap().max_age = Some(10 * 86400);
    r.svc.refresh(&r.ctx).await.unwrap();
    r.advance(12 * 3600 - 59);
    assert!(!r.svc.status(&r.ctx).signed_in);
}

#[tokio::test]
async fn a_401_on_a_read_logs_in_again_once_and_retries() {
    let r = Rig::new().await;
    r.svc.refresh(&r.ctx).await.unwrap();
    r.advance(60);
    r.fake.s.lock().unwrap().valid.clear(); // the server forgot the session (a restart, a rotated secret)
    let snap = r.svc.refresh(&r.ctx).await.unwrap();
    assert_eq!(r.fake.logins(), 2, "one new login, not one per request");
    assert!(snap
        .sections
        .iter()
        .all(|s| s.error.is_none() || s.name.starts_with("sec.")));
    let ov = r
        .fake
        .reqs()
        .into_iter()
        .filter(|q| q.1 == "/api/brain/overview")
        .count();
    assert_eq!(ov, 3, "first refresh, the refused read, its retry");
}

#[tokio::test]
async fn a_read_refused_even_after_a_fresh_login_is_session_refused_without_a_loop() {
    let r = Rig::new().await;
    r.fake.s.lock().unwrap().force_401 = true;
    assert_eq!(code(r.svc.refresh(&r.ctx).await), "session_refused");
    assert_eq!(r.fake.logins(), 1, "the server just issued this cookie and still refuses it: no second login, for any of the five reads");
    // later, outside the fresh window, one re-login per request is allowed
    r.advance(60);
    assert_eq!(code(r.svc.refresh(&r.ctx).await), "session_refused");
    assert!(
        r.fake.logins() <= 2,
        "one more login, not one per read: {}",
        r.fake.logins()
    );
}

#[tokio::test]
async fn a_refused_password_stops_until_the_password_is_changed() {
    let r = Rig::new().await;
    r.fake.s.lock().unwrap().password = "something-else-entirely".into();
    assert_eq!(code(r.svc.refresh(&r.ctx).await), "bad_password");
    assert_eq!(r.fake.logins(), 1);
    assert_eq!(r.svc.status(&r.ctx).blocked, Some("bad_password"));
    for _ in 0..3 {
        assert_eq!(code(r.svc.refresh(&r.ctx).await), "bad_password");
        assert_eq!(code(r.svc.list(&r.ctx, "pages", 0).await), "bad_password");
    }
    r.advance(3600);
    assert_eq!(
        code(r.svc.refresh(&r.ctx).await),
        "bad_password",
        "time does not retry a refused password"
    );
    assert_eq!(
        r.fake.reqs().len(),
        1,
        "nothing was sent after the first refusal"
    );
    // the same password again changes nothing; a different one is tried
    r.svc
        .set_password(
            &r.ctx,
            SecretString::from("something-else-entirely".to_string()),
        )
        .unwrap();
    assert_eq!(
        r.svc.status(&r.ctx).blocked,
        None,
        "a changed password lifts the stop"
    );
    r.svc
        .set_password(&r.ctx, SecretString::from(PASSWORD2.to_string()))
        .unwrap();
    r.fake.s.lock().unwrap().password = PASSWORD2.into();
    r.svc.refresh(&r.ctx).await.unwrap();
    assert_eq!(r.fake.logins(), 2);
}

#[tokio::test]
async fn the_rate_limit_stops_logins_for_its_window() {
    let r = Rig::new().await;
    r.fake.s.lock().unwrap().login = Login::Limit;
    assert_eq!(code(r.svc.refresh(&r.ctx).await), "rate_limited");
    assert_eq!(r.svc.status(&r.ctx).blocked, Some("rate_limited"));
    r.advance(10 * 60);
    assert_eq!(code(r.svc.refresh(&r.ctx).await), "rate_limited");
    assert_eq!(r.fake.logins(), 1, "no second login inside the 15 minutes");
    r.advance(5 * 60 + 1);
    r.fake.s.lock().unwrap().login = Login::Normal;
    r.svc.refresh(&r.ctx).await.unwrap();
    assert_eq!(r.fake.logins(), 2);
}

#[tokio::test]
async fn not_configured_and_no_password_send_nothing() {
    let r = Rig::bare().await;
    assert_eq!(code(r.svc.refresh(&r.ctx).await), "not_configured");
    assert_eq!(code(r.svc.list(&r.ctx, "pages", 0).await), "not_configured");
    r.svc.set_url(&r.ctx, &r.fake.url).unwrap();
    assert_eq!(code(r.svc.refresh(&r.ctx).await), "no_password");
    assert_eq!(code(r.svc.list(&r.ctx, "pages", 0).await), "no_password");
    assert!(r.fake.reqs().is_empty());
    // the cache still answers: everything unread, never zero
    assert!(r
        .svc
        .snapshot(&r.ctx)
        .unwrap()
        .sections
        .iter()
        .all(|s| s.value.is_none()));
}

#[tokio::test]
async fn login_failures_have_their_own_codes() {
    let r = Rig::new().await;
    r.fake.s.lock().unwrap().login = Login::Unset;
    assert_eq!(code(r.svc.refresh(&r.ctx).await), "server_not_set_up");
    r.fake.s.lock().unwrap().login = Login::Hang;
    assert_eq!(code(r.svc.refresh(&r.ctx).await), "timeout");
    // unreachable: a closed port
    let r2 = Rig::bare().await;
    r2.svc.set_url(&r2.ctx, "http://127.0.0.1:1").unwrap();
    r2.svc
        .set_password(&r2.ctx, SecretString::from(PASSWORD.to_string()))
        .unwrap();
    assert_eq!(code(r2.svc.refresh(&r2.ctx).await), "unreachable");
    // TLS: https to a server that speaks plain http
    let r3 = Rig::bare().await;
    r3.svc
        .set_url(&r3.ctx, &r3.fake.url.replace("http://", "https://"))
        .unwrap();
    r3.svc
        .set_password(&r3.ctx, SecretString::from(PASSWORD.to_string()))
        .unwrap();
    let c = code(r3.svc.refresh(&r3.ctx).await);
    assert!(c == "tls" || c == "unreachable", "{c}");
}

#[tokio::test]
async fn a_failed_refresh_keeps_the_cache_and_never_echoes_the_server() {
    let r = Rig::new().await;
    r.svc.refresh(&r.ctx).await.unwrap();
    for p in [
        "/api/brain/overview",
        "/api/brain/health/history",
        "/api/brain/usage",
    ] {
        r.fake.s.lock().unwrap().routes.insert(
            p.into(),
            (500, json!({"detail": "SERVER-BODY-CANARY stack trace"})),
        );
    }
    r.advance(600);
    assert_eq!(code(r.svc.refresh(&r.ctx).await), "server_error");
    let snap = r.svc.snapshot(&r.ctx).unwrap();
    let pages = snap
        .sections
        .iter()
        .find(|s| s.name == "sec.pages")
        .unwrap();
    assert_eq!(
        pages.value.as_ref().unwrap()["count"],
        12,
        "the last good value stays"
    );
    assert_eq!(pages.read_at, Some(T0));
    assert_eq!(
        pages.error.as_deref(),
        Some("The control center reported an error.")
    );
    assert!(!serde_json::to_string(&snap)
        .unwrap()
        .contains("SERVER-BODY-CANARY"));
}

#[tokio::test]
async fn a_route_missing_on_an_older_release_is_not_available() {
    let r = Rig::new().await;
    r.fake.s.lock().unwrap().routes.remove("/api/brain/usage");
    let snap = r.svc.refresh(&r.ctx).await.unwrap();
    let u = snap.sections.iter().find(|s| s.name == "usage_28").unwrap();
    assert_eq!(
        (u.value.is_none(), serde_json::to_value(u.state).unwrap()),
        (true, json!("unavailable"))
    );
}

#[tokio::test]
async fn history_comes_from_the_cache_and_lists_are_read_live() {
    let r = Rig::new().await;
    assert!(
        r.svc
            .history(&r.ctx, "health.brain_score", 28)
            .unwrap()
            .is_empty(),
        "nothing read yet: no points, not zeros"
    );
    r.svc.refresh(&r.ctx).await.unwrap();
    let n = r.fake.reqs().len();
    let pts = r.svc.history(&r.ctx, "health.brain_score", 28).unwrap();
    assert_eq!(
        pts.iter().map(|p| p.value).collect::<Vec<_>>(),
        vec![80.0, 88.0]
    );
    assert_eq!(r.fake.reqs().len(), n, "history made no request");
    let page = r.svc.list(&r.ctx, "pages", 0).await.unwrap();
    assert_eq!((page.rows.len(), page.total), (1, Some(1)));
    assert_eq!(code(r.svc.list(&r.ctx, "../graph", 0).await), "blocked");
    assert_eq!(code(r.svc.history(&r.ctx, "x", 28)), "bad_input");
    assert_eq!(
        code(r.svc.history(&r.ctx, "health.brain_score", 30)),
        "bad_input"
    );
}

#[tokio::test]
async fn the_password_is_keychain_only_and_nowhere_readable() {
    let r = Rig::new().await;
    r.svc.refresh(&r.ctx).await.unwrap();
    r.svc.list(&r.ctx, "pages", 0).await.unwrap();
    // the keychain holds it under its own kind and the brain's id
    let key = cc_session::session::password_key("b1").unwrap();
    assert_eq!(key.account(), "ccpass:b1");
    assert_eq!(r.mem.get(&key).unwrap().unwrap().expose_secret(), PASSWORD);
    // nothing else does: the settings store holds only the URL
    let settings = format!("{:?}", r.settings.0.lock().unwrap());
    assert!(
        !settings.contains(PASSWORD) && !settings.contains("COOKIECANARY"),
        "{settings}"
    );
    assert_eq!(r.settings.0.lock().unwrap().len(), 1);
    // not in the cache file (bytes), not in any directory file under the app data
    let mut checked = 0;
    let mut stack = vec![r.dir.path().to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let b = std::fs::read(&p).unwrap();
                for canary in [PASSWORD.as_bytes(), b"COOKIECANARY", b"PAGE-TEXT-CANARY"] {
                    assert!(
                        !b.windows(canary.len()).any(|w| w == canary),
                        "{} holds a canary",
                        p.display()
                    );
                }
                checked += 1;
            }
        }
    }
    assert!(checked >= 1);
    // not in anything returned to the page
    let st = r.svc.status(&r.ctx);
    let all = [
        serde_json::to_string(&st).unwrap(),
        serde_json::to_string(&r.svc.snapshot(&r.ctx).unwrap()).unwrap(),
        serde_json::to_string(&r.svc.list(&r.ctx, "pages", 0).await.unwrap()).unwrap(),
        format!("{st:?}"),
    ]
    .join("\n");
    assert!(
        !all.contains(PASSWORD)
            && !all.contains("COOKIECANARY")
            && !all.contains("PAGE-TEXT-CANARY"),
        "{all}"
    );
    let keys: Vec<String> = serde_json::to_value(&st)
        .unwrap()
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let mut keys = keys;
    keys.sort();
    assert_eq!(
        keys,
        ["blocked", "configured", "passwordSet", "signedIn", "url"]
    );
    assert!(st.password_set && st.signed_in);
}

#[tokio::test]
async fn no_error_carries_a_password_a_cookie_or_server_text() {
    let r = Rig::new().await;
    let mut texts = vec![];
    r.fake.s.lock().unwrap().login = Login::Wrong;
    texts.push(r.svc.refresh(&r.ctx).await.unwrap_err());
    r.fake.s.lock().unwrap().login = Login::Limit;
    r.svc
        .set_password(&r.ctx, SecretString::from(PASSWORD2.to_string()))
        .unwrap();
    texts.push(r.svc.refresh(&r.ctx).await.unwrap_err());
    texts.push(
        r.svc
            .set_password(&r.ctx, SecretString::from(format!("{PASSWORD}\nline2")))
            .unwrap_err(),
    );
    for e in texts {
        let all = format!("{e} {e:?} {}", serde_json::to_string(&e).unwrap());
        assert!(
            !all.contains(PASSWORD) && !all.contains(PASSWORD2) && !all.contains("COOKIECANARY"),
            "{all}"
        );
        assert!(
            all.starts_with("[dashboard/") || all.contains("[dashboard/"),
            "{all}"
        );
    }
}

#[tokio::test]
async fn password_and_url_rules() {
    let r = Rig::bare().await;
    for bad in ["", "has\nnewline", "tab\there", &"x".repeat(1025)] {
        assert_eq!(
            code(
                r.svc
                    .set_password(&r.ctx, SecretString::from(bad.to_string()))
            ),
            "bad_input",
            "{bad:?}"
        );
    }
    assert!(!r.svc.status(&r.ctx).password_set);
    let ok = r
        .svc
        .set_password(
            &r.ctx,
            SecretString::from("a password with spaces".to_string()),
        )
        .unwrap();
    assert!(
        ok.password_set,
        "spaces are part of a password and are kept"
    );
    assert!(!r.svc.clear_password(&r.ctx).unwrap().password_set);
    // URL: https only (a private address only with the brain's opt-in), an origin only, no userinfo
    let strict = BrainCtx {
        allow_private: false,
        ..r.ctx.clone()
    };
    for bad in [
        "http://control.example.com",
        "https://u:p@control.example.com",
        "https://control.example.com/app",
        "https://control.example.com/?q=1",
        "ftp://x.example.com",
        "not a url",
        "https://127.0.0.1",
        "https://10.0.0.5",
    ] {
        assert_eq!(code(r.svc.set_url(&strict, bad)), "bad_input", "{bad}");
    }
    assert!(!r.svc.status(&strict).configured);
    let st = r
        .svc
        .set_url(&strict, " https://control.example.com:8443/ ")
        .unwrap();
    assert_eq!(st.url.as_deref(), Some("https://control.example.com:8443"));
    assert!(st.configured);
    let off = r.svc.set_url(&strict, "").unwrap();
    assert!(
        (!off.configured, off.url.is_none()) == (true, true),
        "an empty URL removes it: the brain shows its MCP view only"
    );
}

#[tokio::test]
async fn changing_the_url_or_clearing_the_password_ends_the_session() {
    let r = Rig::new().await;
    r.svc.refresh(&r.ctx).await.unwrap();
    assert!(r.svc.status(&r.ctx).signed_in);
    r.svc.clear_password(&r.ctx).unwrap();
    assert!(!r.svc.status(&r.ctx).signed_in);
    assert_eq!(code(r.svc.refresh(&r.ctx).await), "no_password");
    r.svc
        .set_password(&r.ctx, SecretString::from(PASSWORD.to_string()))
        .unwrap();
    r.svc.refresh(&r.ctx).await.unwrap();
    assert_eq!(r.fake.logins(), 2, "a new password means a new login");
    r.svc.set_url(&r.ctx, &r.fake.url).unwrap();
    assert!(!r.svc.status(&r.ctx).signed_in, "a new URL starts over");
}

#[tokio::test]
async fn two_brains_have_their_own_session_password_and_cache() {
    let r = Rig::new().await;
    let other = BrainCtx {
        id: BrainId::parse("b2").unwrap(),
        ..r.ctx.clone()
    };
    r.svc.set_url(&other, &r.fake.url).unwrap();
    assert_eq!(
        code(r.svc.refresh(&other).await),
        "no_password",
        "b1's password is not b2's"
    );
    r.svc.refresh(&r.ctx).await.unwrap();
    assert!(
        r.svc
            .snapshot(&other)
            .unwrap()
            .sections
            .iter()
            .all(|s| s.value.is_none()),
        "nor its cache"
    );
    assert!(!r.svc.status(&other).signed_in);
}

#[test]
fn only_gets_after_the_login_by_construction() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
    let code_only = |s: String| -> String {
        s.lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let verbs = [
        ".post(",
        ".put(",
        ".delete(",
        ".patch(",
        ".request(",
        "Method::POST",
        "Method::PUT",
        "Method::DELETE",
        "Method::PATCH",
    ];
    // the client every dashboard read goes through: no verb but GET
    let client =
        code_only(std::fs::read_to_string(root.join("../brain-client/src/cc_client.rs")).unwrap());
    for v in verbs {
        assert!(!client.contains(v), "cc_client.rs has {v}");
    }
    assert!(client.contains(".get(url.clone())"));
    // the service issues nothing itself
    let service = code_only(read("src/service.rs"));
    for v in [
        ".post(",
        ".put(",
        ".patch(",
        ".request(",
        "Method::",
        "reqwest",
    ] {
        assert!(!service.contains(v), "service.rs has {v}");
    }
    // the session's only POST is the login, to /api/login
    let session = code_only(read("src/session.rs"));
    assert_eq!(session.matches(".post(").count(), 1);
    for v in [".put(", ".delete(", ".patch(", ".request("] {
        assert!(!session.contains(v), "session.rs has {v}");
    }
    assert!(session.contains("join(\"/api/login\")"));
    // and the read routes are exactly the five GETs the dashboard needs
    for route in [
        "/api/brain/overview",
        "/api/brain/health/history",
        "/api/brain/usage",
        "/api/brain/list/",
    ] {
        assert!(client.contains(route), "{route}");
    }
    for banned in [
        "/api/brain/nl/",
        "/api/brain/tokens",
        "/api/config",
        "/api/password",
        "/api/apply",
        "execute",
        "/plan",
    ] {
        assert!(!client.contains(banned), "cc_client.rs mentions {banned}");
    }
}

#[test]
fn the_password_is_read_only_in_this_crate_and_never_in_brain_client() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let bc = root.join("../brain-client/src");
    for e in std::fs::read_dir(bc).unwrap() {
        let p = e.unwrap().path();
        let s = std::fs::read_to_string(&p).unwrap();
        assert!(
            !s.contains("ccpass"),
            "{} knows the control-center password key",
            p.display()
        );
    }
    let src = std::fs::read_to_string(root.join("src/service.rs")).unwrap();
    assert!(
        !src.contains(".get(&key") && !src.contains("expose_secret()\n"),
        "the service reads no password back"
    );
    // set/clear/status are the whole password surface of the service
    for f in [
        "pub fn set_password",
        "pub fn clear_password",
        "pub fn status",
    ] {
        assert!(src.contains(f), "{f}");
    }
    assert!(!src.contains("pub fn get_password") && !src.contains("pub fn password("));
}

#[test]
fn the_url_setting_is_a_private_file_that_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let st = cc_session::FileSettings::open(dir.path());
    assert_eq!(st.get("dashboard_cc:b1"), None);
    st.set("dashboard_cc:b1", "https://control.example.com")
        .unwrap();
    assert_eq!(
        cc_session::FileSettings::open(dir.path())
            .get("dashboard_cc:b1")
            .as_deref(),
        Some("https://control.example.com")
    );
    let f = dir.path().join("dashboard-cc.json");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert!(!dir.path().join("dashboard-cc.json.tmp").exists());
    // a corrupt file starts empty rather than failing
    std::fs::write(&f, b"not json").unwrap();
    assert_eq!(
        cc_session::FileSettings::open(dir.path()).get("dashboard_cc:b1"),
        None
    );
}

/// The Tauri commands hold the service in managed state and await its futures: it must be `Send + Sync`, and so must they.
#[allow(dead_code)]
fn the_service_and_its_futures_are_send(svc: &DashboardService, ctx: &BrainCtx) {
    fn send<T: Send>(_: &T) {}
    fn send_sync<T: Send + Sync>() {}
    send_sync::<DashboardService>();
    send_sync::<cc_session::FileSettings>();
    send(&svc.refresh(ctx));
    send(&svc.list(ctx, "pages", 0));
}
