//! LCC-30 step 2: the dashboard cache and the control-center client, against a fake control center.
//! No credential is stored or obtained anywhere: the auth seam is a test fake.

use async_trait::async_trait;
use axum::{extract::State, http::StatusCode, response::IntoResponse, Router};
use brain_client::cc_client::{CcConfig, CcError, ControlCenterAuth, ControlCenterClient};
use brain_client::dash::{Fresh, Point, SectionState, KEEP_DAYS, MAX_POINTS_PER_METRIC};
use brain_client::dash_sync::{refresh, snapshot};
use brain_client::id::BrainId;
use brain_client::store::BrainStore;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const NOW: i64 = 1_795_437_005; // 2026-11-23T12:30:05Z
const CANARY_TEXT: &str = "PAGE-BODY-CANARY the private text of a page";
const CANARY_SECRET: &str = "gbrain_tok_CANARY_SECRET_VALUE";
const AUTH_VALUE: &str = "owner-session-CANARY-credential";

#[derive(Clone)]
struct Reply {
    status: u16,
    body: String,
    delay_ms: u64,
    location: Option<&'static str>,
}

fn ok(v: Value) -> Reply {
    Reply {
        status: 200,
        body: v.to_string(),
        delay_ms: 0,
        location: None,
    }
}
fn status(code: u16) -> Reply {
    Reply {
        status: code,
        body: "{}".into(),
        delay_ms: 0,
        location: None,
    }
}

#[derive(Default)]
struct Fake {
    routes: Mutex<HashMap<String, Reply>>,
    seen: Mutex<Vec<(String, Option<String>)>>, // path?query, the x-test-auth header
}

async fn handler(
    State(f): State<Arc<Fake>>,
    req: axum::extract::Request,
) -> axum::response::Response {
    let key = req.uri().path().to_string();
    let pq = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_default();
    let auth = req
        .headers()
        .get("x-test-auth")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    f.seen.lock().unwrap().push((pq, auth));
    let reply = f.routes.lock().unwrap().get(&key).cloned();
    match reply {
        None => StatusCode::NOT_FOUND.into_response(),
        Some(r) => {
            if r.delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(r.delay_ms)).await;
            }
            let mut b = axum::response::Response::builder()
                .status(r.status)
                .header("content-type", "application/json");
            if let Some(l) = r.location {
                b = b.header("location", l);
            }
            b.body(axum::body::Body::from(r.body)).unwrap()
        }
    }
}

struct Server {
    url: String,
    fake: Arc<Fake>,
    _task: tokio::task::JoinHandle<()>,
}

impl Server {
    async fn start() -> Self {
        let fake = Arc::new(Fake::default());
        let app = Router::new().fallback(handler).with_state(fake.clone());
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let _ = axum::serve(l, app).await;
        });
        Self {
            url,
            fake,
            _task: task,
        }
    }
    fn set(&self, path: &str, r: Reply) {
        self.fake.routes.lock().unwrap().insert(path.to_string(), r);
    }
    fn seen_paths(&self) -> Vec<String> {
        self.fake
            .seen
            .lock()
            .unwrap()
            .iter()
            .map(|(p, _)| p.clone())
            .collect()
    }
}

/// The test credential source: puts a header on each request; on a 401 it may "renew" once.
struct FakeAuth {
    value: Mutex<String>,
    renews_to: Option<&'static str>,
    renewals: Mutex<u32>,
    none: bool,
}
impl FakeAuth {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            value: Mutex::new(AUTH_VALUE.into()),
            renews_to: None,
            renewals: Mutex::new(0),
            none: false,
        })
    }
}
#[async_trait]
impl ControlCenterAuth for FakeAuth {
    async fn authorize(
        &self,
        req: reqwest::RequestBuilder,
    ) -> Result<reqwest::RequestBuilder, CcError> {
        if self.none {
            return Err(CcError::NoPassword);
        }
        let v = self.value.lock().unwrap().clone();
        Ok(req.header("x-test-auth", v))
    }
    async fn rejected(&self) -> bool {
        match self.renews_to {
            Some(n) => {
                *self.value.lock().unwrap() = n.into();
                *self.renewals.lock().unwrap() += 1;
                true
            }
            None => false,
        }
    }
}

fn client(s: &Server, auth: Arc<dyn ControlCenterAuth>) -> ControlCenterClient {
    let mut cfg = CcConfig::new(&s.url);
    cfg.allow_private_network = true; // the fake is on loopback; a real control center is public https
    cfg.timeout = Duration::from_millis(600);
    ControlCenterClient::new(&cfg, auth).unwrap()
}

fn store(t: &tempfile::TempDir) -> BrainStore {
    BrainStore::open(t.path(), &BrainId::parse("b1").unwrap(), "fp").unwrap()
}

fn overview() -> Value {
    json!({
        "identity": {"version": "0.60.619.0", "engine": "postgres", "page_count": 120},
        "snapshot": {"read_at": "2026-11-23T12:25:00Z", "age_s": 300, "status": "ok", "stale": false},
        "sections": {
            "pages": {"state": "ok", "count": 120, "message": "", "read_at": 1795436700.0, "error": null,
                       "data": {"by_type": {"project": 40, "note": 80}, "total": 120, "body": CANARY_TEXT}},
            "health": {"state": "ok", "count": 1, "data": {"brain_score": 88, "components": {"embed": 35}}},
            "tokens": {"state": "ok", "count": 2, "data": [
                {"name": "asks", "last_used": "2026-11-22T00:00:00Z", "token": CANARY_SECRET},
                {"name": "claude-code-server", "last_used": "2026-11-23T00:00:00Z"}]},
            "orphans": {"state": "error", "count": null, "message": "cli failed", "data": null},
            "db_graph": {"state": "ok", "data": {"nodes": 5}}
        }
    })
}

fn history() -> Value {
    json!({"days": 90, "step_hours": 24, "columns": ["brain_score", "embed"],
           "rows": [
             {"at": "2026-11-21T00:00:00Z", "brain_score": 80, "embed": 30},
             {"at": "2026-11-22T00:00:00Z", "brain_score": 84, "embed": 33},
             {"at": "2026-11-23T00:00:00Z", "brain_score": 88, "embed": 35}],
           "reset": null})
}

fn usage(days: u32) -> Value {
    json!({"window": {"days": days, "from": "2026-11-01", "to": "2026-11-23"}, "status": "ok",
           "totals": {"calls": 1000, "reads": 900, "errors": 3, "tokens": 2},
           "tokens": [{"token_name": "asks", "label": "asks", "kind": "service", "calls": 600, "reads": 500,
                        "errors": 1, "last_used": "2026-11-22T00:00:00Z", "weekly": [100, 200, 300], "flag": null}]})
}

fn serve_all(s: &Server) {
    s.set("/api/brain/overview", ok(overview()));
    s.set("/api/brain/health/history", ok(history()));
    for d in [7, 28, 90] {
        let _ = d;
    }
    s.set("/api/brain/usage", ok(usage(28)));
}

#[tokio::test]
async fn nothing_read_yet_is_unread_never_zero() {
    let t = tempfile::tempdir().unwrap();
    let snap = snapshot(&store(&t), NOW).unwrap();
    assert_eq!(snap.sections.len(), 5);
    for s in &snap.sections {
        assert_eq!(s.state, SectionState::Unread, "{}", s.name);
        assert!(
            s.value.is_none() && s.read_at.is_none() && s.error.is_none(),
            "{}",
            s.name
        );
    }
    assert!(snap.metrics.is_empty());
}

#[tokio::test]
async fn a_refresh_fills_every_section_with_its_read_time() {
    let s = Server::start().await;
    serve_all(&s);
    let t = tempfile::tempdir().unwrap();
    let st = store(&t);
    let rep = refresh(&st, &client(&s, FakeAuth::new()), NOW)
        .await
        .unwrap();
    assert!(rep.unavailable.is_empty());
    // orphans errored on the control center: it has no good value, so it shows an error, not a number
    assert_eq!(
        rep.failed,
        vec![("sec.orphans".to_string(), "section".to_string())]
    );
    let snap = snapshot(&st, NOW + 60).unwrap();
    let by = |n: &str| snap.sections.iter().find(|x| x.name == n).unwrap().clone();
    let pages = by("sec.pages");
    assert_eq!((pages.state, pages.read_at), (SectionState::Ok, Some(NOW)));
    assert_eq!(pages.value.as_ref().unwrap()["count"], 120);
    assert_eq!(
        pages.value.as_ref().unwrap()["data"]["by_type"]["project"],
        40
    );
    assert_eq!(by("sec.orphans").state, SectionState::Error);
    assert!(by("sec.orphans").value.is_none());
    assert!(
        snap.sections.iter().all(|x| x.name != "sec.db_graph"),
        "db_* sections are not shown"
    );
    assert_eq!(by("usage_90").state, SectionState::Ok);
    assert_eq!(by("history").state, SectionState::Ok);
    assert!(snap.metrics.contains(&"health.brain_score".to_string()));
    let pts = st.dash_points("health.brain_score", 7, NOW).unwrap();
    assert_eq!(
        pts.iter().map(|p| p.value).collect::<Vec<_>>(),
        vec![80.0, 84.0, 88.0]
    );
}

#[tokio::test]
async fn the_cache_holds_no_secret_and_no_page_text() {
    let s = Server::start().await;
    serve_all(&s);
    let t = tempfile::tempdir().unwrap();
    let st = store(&t);
    refresh(&st, &client(&s, FakeAuth::new()), NOW)
        .await
        .unwrap();
    let dump = st
        .with_conn(|c| {
            let mut out = String::new();
            let mut a = c.prepare("SELECT name, state, value_json, error FROM dash_section")?;
            let rows = a.query_map([], |r| {
                Ok(format!(
                    "{:?}|{:?}|{:?}|{:?}",
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?
                ))
            })?;
            for r in rows {
                out.push_str(&r?);
            }
            let mut b = c.prepare("SELECT metric, ts, value FROM dash_point")?;
            let rows = b.query_map([], |r| {
                Ok(format!(
                    "{:?}{:?}{:?}",
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, f64>(2)?
                ))
            })?;
            for r in rows {
                out.push_str(&r?);
            }
            Ok(out)
        })
        .unwrap();
    assert!(dump.contains("asks"), "names are kept");
    for canary in [
        CANARY_TEXT,
        "PAGE-BODY-CANARY",
        CANARY_SECRET,
        "CANARY_SECRET",
        AUTH_VALUE,
    ] {
        assert!(!dump.contains(canary), "{canary} reached the cache");
    }
    // and not the whole file, either
    let raw = std::fs::read(t.path().join("brains/b1/brain.db")).unwrap();
    for canary in [
        &b"PAGE-BODY-CANARY"[..],
        b"CANARY_SECRET",
        AUTH_VALUE.as_bytes(),
    ] {
        assert!(!raw.windows(canary.len()).any(|w| w == canary));
    }
}

#[tokio::test]
async fn the_credential_goes_on_every_request_and_only_there() {
    let s = Server::start().await;
    serve_all(&s);
    let t = tempfile::tempdir().unwrap();
    refresh(&store(&t), &client(&s, FakeAuth::new()), NOW)
        .await
        .unwrap();
    let seen = s.fake.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 5, "overview, history, usage x3");
    assert!(seen.iter().all(|(_, a)| a.as_deref() == Some(AUTH_VALUE)));
    assert!(
        seen.iter().all(|(p, _)| !p.contains(AUTH_VALUE)),
        "never in a URL"
    );
}

#[tokio::test]
async fn a_failed_read_keeps_the_last_good_value_with_an_error_mark() {
    let s = Server::start().await;
    serve_all(&s);
    let t = tempfile::tempdir().unwrap();
    let st = store(&t);
    let c = client(&s, FakeAuth::new());
    refresh(&st, &c, NOW).await.unwrap();
    s.set("/api/brain/overview", status(503));
    s.set("/api/brain/usage", ok(json!({"nope": true})));
    let rep = refresh(&st, &c, NOW + 600).await.unwrap();
    assert!(rep
        .failed
        .iter()
        .any(|(n, c)| n == "sec.pages" && c == "server_error"));
    assert!(rep
        .failed
        .iter()
        .any(|(n, c)| n == "usage_28" && c == "malformed"));
    let snap = snapshot(&st, NOW + 600).unwrap();
    let pages = snap
        .sections
        .iter()
        .find(|x| x.name == "sec.pages")
        .unwrap();
    assert_eq!(pages.state, SectionState::Ok);
    assert_eq!(pages.read_at, Some(NOW), "the time is the last good read's");
    assert_eq!(
        pages.value.as_ref().unwrap()["count"],
        120,
        "still 120, not 0"
    );
    assert_eq!(
        pages.error.as_deref(),
        Some("The control center reported an error."),
        "the fixed message, not the server's text"
    );
    let u = snap.sections.iter().find(|x| x.name == "usage_28").unwrap();
    assert!(u.value.is_some() && u.error.is_some());
    // a later good read clears the mark
    serve_all(&s);
    refresh(&st, &c, NOW + 1200).await.unwrap();
    let pages = snapshot(&st, NOW + 1200)
        .unwrap()
        .sections
        .into_iter()
        .find(|x| x.name == "sec.pages")
        .unwrap();
    assert_eq!((pages.read_at, pages.error), (Some(NOW + 1200), None));
}

#[tokio::test]
async fn a_first_failure_is_an_error_with_no_value() {
    let s = Server::start().await;
    s.set("/api/brain/overview", status(500));
    s.set("/api/brain/health/history", status(500));
    s.set("/api/brain/usage", status(500));
    let t = tempfile::tempdir().unwrap();
    let st = store(&t);
    refresh(&st, &client(&s, FakeAuth::new()), NOW)
        .await
        .unwrap();
    for sec in snapshot(&st, NOW).unwrap().sections {
        assert_eq!(sec.state, SectionState::Error, "{}", sec.name);
        assert!(sec.value.is_none() && sec.read_at.is_none() && sec.error.is_some());
    }
}

#[tokio::test]
async fn a_route_missing_on_an_older_release_is_not_available_never_zero() {
    let s = Server::start().await;
    serve_all(&s);
    s.fake.routes.lock().unwrap().remove("/api/brain/usage"); // an older release: 404
    let t = tempfile::tempdir().unwrap();
    let st = store(&t);
    let rep = refresh(&st, &client(&s, FakeAuth::new()), NOW)
        .await
        .unwrap();
    assert_eq!(rep.unavailable, vec!["usage_7", "usage_28", "usage_90"]);
    let snap = snapshot(&st, NOW).unwrap();
    for n in ["usage_7", "usage_28", "usage_90"] {
        let u = snap.sections.iter().find(|x| x.name == n).unwrap();
        assert_eq!(
            (u.state, u.value.is_none(), u.read_at),
            (SectionState::Unavailable, true, None),
            "{n}"
        );
    }
    assert_eq!(
        snap.sections
            .iter()
            .find(|x| x.name == "history")
            .unwrap()
            .state,
        SectionState::Ok,
        "others still read"
    );
    // 405 and 501 are the same
    for code in [405, 501] {
        s.set("/api/brain/usage", status(code));
        let dir = tempfile::tempdir().unwrap();
        let st2 = store(&dir);
        let rep = refresh(&st2, &client(&s, FakeAuth::new()), NOW)
            .await
            .unwrap();
        assert_eq!(rep.unavailable.len(), 3, "{code}");
    }
}

#[tokio::test]
async fn usage_off_on_the_control_center_is_not_available() {
    let s = Server::start().await;
    serve_all(&s);
    let mut off = usage(28);
    off["status"] = "off".into();
    s.set("/api/brain/usage", ok(off));
    let t = tempfile::tempdir().unwrap();
    let rep = refresh(&store(&t), &client(&s, FakeAuth::new()), NOW)
        .await
        .unwrap();
    assert_eq!(rep.unavailable.len(), 3);
}

#[tokio::test]
async fn unauthorised_and_forbidden_are_told_apart_and_keep_the_cache() {
    let s = Server::start().await;
    serve_all(&s);
    let t = tempfile::tempdir().unwrap();
    let st = store(&t);
    let c = client(&s, FakeAuth::new());
    refresh(&st, &c, NOW).await.unwrap();
    assert_eq!(c.overview(false).await.map(|_| ()), Ok(()));
    s.set("/api/brain/overview", status(401));
    assert_eq!(
        c.overview(false).await.unwrap_err(),
        CcError::SessionRefused
    );
    s.set("/api/brain/overview", status(403));
    assert_eq!(c.overview(false).await.unwrap_err(), CcError::Forbidden);
    let rep = refresh(&st, &c, NOW + 10).await.unwrap();
    assert!(rep
        .failed
        .iter()
        .any(|(n, c)| n == "sec.pages" && c == "forbidden"));
    let pages = st.dash_section("sec.pages").unwrap();
    assert_eq!(pages.value.unwrap()["count"], 120);
}

#[tokio::test]
async fn a_401_lets_the_seam_renew_once_and_retries_once() {
    let s = Server::start().await;
    s.set("/api/brain/overview", ok(overview()));
    // the fake answers 401 until the renewed value arrives: here a route that always 401s, to count the retries
    s.set("/api/brain/usage", status(401));
    let auth = Arc::new(FakeAuth {
        value: Mutex::new("old".into()),
        renews_to: Some("renewed"),
        renewals: Mutex::new(0),
        none: false,
    });
    let c = client(&s, auth.clone());
    assert_eq!(c.usage(7).await.unwrap_err(), CcError::SessionRefused);
    assert_eq!(
        *auth.renewals.lock().unwrap(),
        1,
        "renewed once, not in a loop"
    );
    let seen = s.fake.seen.lock().unwrap().clone();
    let auths: Vec<_> = seen.iter().map(|(_, a)| a.clone().unwrap()).collect();
    assert_eq!(
        auths,
        vec!["old", "renewed"],
        "the retry carries the renewed credential"
    );
}

#[tokio::test]
async fn no_credentials_is_reported_and_nothing_is_sent() {
    let s = Server::start().await;
    serve_all(&s);
    let auth = Arc::new(FakeAuth {
        value: Mutex::new(String::new()),
        renews_to: None,
        renewals: Mutex::new(0),
        none: true,
    });
    let c = client(&s, auth);
    assert_eq!(c.overview(false).await.unwrap_err(), CcError::NoPassword);
    assert!(s.seen_paths().is_empty());
}

#[tokio::test]
async fn timeouts_malformed_json_wrong_shapes_and_big_answers() {
    let s = Server::start().await;
    let c = client(&s, FakeAuth::new());
    s.set(
        "/api/brain/overview",
        Reply {
            status: 200,
            body: "{}".into(),
            delay_ms: 2000,
            location: None,
        },
    );
    assert_eq!(c.overview(false).await.unwrap_err(), CcError::Timeout);
    s.set(
        "/api/brain/overview",
        Reply {
            status: 200,
            body: "<html>login</html>".into(),
            delay_ms: 0,
            location: None,
        },
    );
    assert_eq!(
        c.overview(false).await.unwrap_err(),
        CcError::Malformed("not JSON")
    );
    s.set("/api/brain/overview", ok(json!({"sections": 5})));
    assert!(matches!(
        c.overview(false).await.unwrap_err(),
        CcError::Malformed(_)
    ));
    s.set("/api/brain/overview", ok(json!([1, 2])));
    assert!(matches!(
        c.overview(false).await.unwrap_err(),
        CcError::Malformed(_)
    ));
    s.set(
        "/api/brain/health/history",
        ok(json!({"rows": [{"at": "yesterday", "brain_score": 1}]})),
    );
    assert_eq!(
        c.health_history(30).await.unwrap_err(),
        CcError::Malformed("history time")
    );
    s.set(
        "/api/brain/overview",
        Reply {
            status: 200,
            body: "x".repeat(5 * 1024 * 1024),
            delay_ms: 0,
            location: None,
        },
    );
    assert_eq!(c.overview(false).await.unwrap_err(), CcError::TooLarge);
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let s = Server::start().await;
    s.set(
        "/api/brain/overview",
        Reply {
            status: 302,
            body: String::new(),
            delay_ms: 0,
            location: Some("http://127.0.0.1:1/"),
        },
    );
    let c = client(&s, FakeAuth::new());
    assert_eq!(
        c.overview(false).await.unwrap_err(),
        CcError::Blocked("redirect")
    );
    assert_eq!(s.seen_paths().len(), 1);
}

#[tokio::test]
async fn the_origin_obeys_the_network_policy() {
    let a = FakeAuth::new();
    // plain http to a public name, userinfo, a private address without the opt-in, a path, junk
    for bad in [
        "http://control.example.com",
        "https://user:pw@control.example.com",
        "https://127.0.0.1",
        "https://10.0.0.5",
        "https://control.example.com/app",
        "https://control.example.com/?x=1",
        "not a url",
        "ftp://control.example.com",
    ] {
        assert!(
            ControlCenterClient::new(&CcConfig::new(bad), a.clone()).is_err(),
            "{bad}"
        );
    }
    assert!(
        ControlCenterClient::new(&CcConfig::new("https://control.example.com"), a.clone()).is_ok()
    );
    assert!(
        ControlCenterClient::new(&CcConfig::new("https://control.example.com:8443/"), a).is_ok()
    );
}

#[tokio::test]
async fn arguments_are_checked_before_anything_is_sent() {
    let s = Server::start().await;
    let c = client(&s, FakeAuth::new());
    assert_eq!(
        c.health_history(0).await.unwrap_err(),
        CcError::Blocked("days")
    );
    assert_eq!(
        c.health_history(91).await.unwrap_err(),
        CcError::Blocked("days")
    );
    assert_eq!(c.usage(30).await.unwrap_err(), CcError::Blocked("days"));
    assert_eq!(
        c.list("../graph", 0, 50).await.unwrap_err(),
        CcError::Blocked("kind")
    );
    assert_eq!(
        c.list("pages", 0, 0).await.unwrap_err(),
        CcError::Blocked("page")
    );
    assert_eq!(
        c.list("pages", 0, 101).await.unwrap_err(),
        CcError::Blocked("page")
    );
    assert!(s.seen_paths().is_empty());
}

#[tokio::test]
async fn a_list_page_is_parsed_for_display_and_not_cached() {
    let s = Server::start().await;
    s.set(
        "/api/brain/list/pages",
        ok(json!({"kind": "pages", "offset": 50, "limit": 50, "total": 120, "next_offset": 100, "brain_wide": true,
                  "rows": [{"slug": "a/b", "title": "A title", "tags": ["x", "y"], "nested": {"drop": 1}, "n": 3},
                           {"slug": "a/c", "title": "t\u{0}\u{1b}x"}]})),
    );
    let t = tempfile::tempdir().unwrap();
    let st = store(&t);
    let p = client(&s, FakeAuth::new())
        .list("pages", 50, 50)
        .await
        .unwrap();
    assert_eq!(
        (p.offset, p.limit, p.total, p.next_offset, p.brain_wide),
        (50, 50, Some(120), Some(100), true)
    );
    assert_eq!(p.rows.len(), 2);
    assert_eq!(p.rows[0]["title"], "A title");
    assert!(!p.rows[0].contains_key("nested"));
    assert_eq!(p.rows[1]["title"], "tx");
    assert!(s.seen_paths()[0].starts_with("/api/brain/list/pages?"));
    assert!(
        st.dash_sections().unwrap().is_empty(),
        "lists are not stored"
    );
    // the last page has no next
    s.set(
        "/api/brain/list/pages",
        ok(json!({"rows": [], "offset": 100, "limit": 50, "total": 120, "next_offset": null})),
    );
    assert_eq!(
        client(&s, FakeAuth::new())
            .list("pages", 100, 50)
            .await
            .unwrap()
            .next_offset,
        None
    );
}

#[tokio::test]
async fn points_older_than_ninety_days_and_beyond_the_cap_are_pruned() {
    let t = tempfile::tempdir().unwrap();
    let st = store(&t);
    let day = 86_400;
    let pts: Vec<Point> = [0i64, 30, 89, 90, 91, 120]
        .iter()
        .map(|d| Point {
            ts: NOW - d * day,
            value: *d as f64,
        })
        .collect();
    let n = st.dash_put_points("health.brain_score", &pts, NOW).unwrap();
    assert_eq!(n, 4, "the 91- and 120-day-old points are not stored");
    let all = st.dash_points("health.brain_score", 90, NOW).unwrap();
    assert_eq!(
        all.iter().map(|p| p.value as i64).collect::<Vec<_>>(),
        vec![90, 89, 30, 0]
    );
    // 7 and 28 day windows
    assert_eq!(
        st.dash_points("health.brain_score", 7, NOW).unwrap().len(),
        1
    );
    assert_eq!(
        st.dash_points("health.brain_score", 28, NOW).unwrap().len(),
        1
    );
    // an old stored point is deleted by a later write
    let later = NOW + 5 * day;
    st.dash_put_points(
        "health.brain_score",
        &[Point {
            ts: later,
            value: 1.0,
        }],
        later,
    )
    .unwrap();
    assert!(st
        .dash_points("health.brain_score", 90, later)
        .unwrap()
        .iter()
        .all(|p| p.ts >= later - KEEP_DAYS * day));
    // the per-metric cap keeps the newest
    let many: Vec<Point> = (0..MAX_POINTS_PER_METRIC + 50)
        .map(|i| Point {
            ts: later - i * 60,
            value: i as f64,
        })
        .collect();
    st.dash_put_points("m", &many, later).unwrap();
    let kept = st.dash_points("m", 90, later).unwrap();
    assert_eq!(kept.len() as i64, MAX_POINTS_PER_METRIC);
    assert_eq!(kept.last().unwrap().ts, later, "the newest point stays");
    // non-finite and invalid names
    assert_eq!(
        st.dash_put_points(
            "m",
            &[Point {
                ts: later,
                value: f64::NAN
            }],
            later
        )
        .unwrap(),
        0
    );
    assert!(st.dash_put_points("bad metric!", &pts, NOW).is_err());
}

#[tokio::test]
async fn a_good_value_is_only_replaced_by_a_good_value() {
    let t = tempfile::tempdir().unwrap();
    let st = store(&t);
    st.dash_put_section(
        "sec.pages",
        Fresh::Good(SectionState::Ok, json!({"count": 5})),
        100,
    )
    .unwrap();
    st.dash_put_section("sec.pages", Fresh::Failed("boom\u{0}\n".repeat(100)), 200)
        .unwrap();
    let s = st.dash_section("sec.pages").unwrap();
    assert_eq!(
        (s.read_at, s.value.clone().unwrap()["count"].clone()),
        (Some(100), json!(5))
    );
    assert!(
        s.error.as_deref().unwrap().chars().count() <= 200
            && !s.error.as_deref().unwrap().contains('\u{0}')
    );
    // a route that is gone replaces it, with no value and no number
    st.dash_put_section("sec.pages", Fresh::Unavailable, 300)
        .unwrap();
    let s = st.dash_section("sec.pages").unwrap();
    assert_eq!(
        (s.state, s.value, s.read_at),
        (SectionState::Unavailable, None, None)
    );
    // a non-good state cannot be passed as good
    assert!(st
        .dash_put_section("sec.pages", Fresh::Good(SectionState::Error, json!(1)), 400)
        .is_err());
    assert!(st
        .dash_put_section("bad name", Fresh::Unavailable, 400)
        .is_err());
    // a huge list is cut by the projection, so a stored value stays small
    let big = json!({"count": (0..60_000).collect::<Vec<i64>>()});
    st.dash_put_section("sec.big", Fresh::Good(SectionState::Ok, big), 500)
        .unwrap();
    assert_eq!(
        st.dash_section("sec.big").unwrap().value.unwrap()["count"]
            .as_array()
            .unwrap()
            .len(),
        100
    );
}

#[tokio::test]
async fn an_older_database_gains_the_dashboard_tables_and_keeps_its_data() {
    let t = tempfile::tempdir().unwrap();
    let id = BrainId::parse("b1").unwrap();
    {
        let st = BrainStore::open(t.path(), &id, "fp").unwrap();
        st.cache_put("k", "t", b"cached", None, true).unwrap();
        st.with_conn(|c| {
            c.execute_batch(
                "DROP TABLE dash_section; DROP TABLE dash_point; PRAGMA user_version = 2;",
            )
        })
        .unwrap();
    }
    let st = BrainStore::open(t.path(), &id, "fp").unwrap();
    assert_eq!(
        st.with_conn(|c| c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)))
            .unwrap(),
        3
    );
    assert_eq!(st.cache_get("k", 0).unwrap().unwrap().value, b"cached");
    assert_eq!(
        st.dash_section("sec.pages").unwrap().state,
        SectionState::Unread
    );
    // and opening a v3 database again changes nothing
    st.dash_put_section("x", Fresh::Good(SectionState::Ok, json!({"n": 1})), 1)
        .unwrap();
    drop(st);
    assert_eq!(
        BrainStore::open(t.path(), &id, "fp")
            .unwrap()
            .dash_section("x")
            .unwrap()
            .state,
        SectionState::Ok
    );
}

#[tokio::test]
async fn one_brains_dashboard_is_not_anothers() {
    let t = tempfile::tempdir().unwrap();
    let a = BrainStore::open(t.path(), &BrainId::parse("a").unwrap(), "fp").unwrap();
    let b = BrainStore::open(t.path(), &BrainId::parse("b").unwrap(), "fp").unwrap();
    a.dash_put_section(
        "sec.pages",
        Fresh::Good(SectionState::Ok, json!({"count": 1})),
        1,
    )
    .unwrap();
    assert_eq!(
        b.dash_section("sec.pages").unwrap().state,
        SectionState::Unread
    );
}

#[test]
fn the_reason_codes_equal_the_webviews_table() {
    // fixtures/dashboard/reason-codes.json is read by this test and by the webview's test: they cannot drift
    let raw = include_str!("../../../../fixtures/dashboard/reason-codes.json");
    let fx: Value = serde_json::from_str(raw).unwrap();
    let got: Vec<(String, String)> = fx["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["code"].as_str().unwrap().to_string(),
                r["message"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let want: Vec<(String, String)> = brain_client::cc_client::REASONS
        .iter()
        .map(|(c, m)| (c.to_string(), m.to_string()))
        .collect();
    assert_eq!(got, want);
    // every error variant's code is in the table and its text is that code's message
    use CcError::*;
    for e in [
        NotConfigured,
        NoPassword,
        BadPassword,
        RateLimited,
        SessionRefused,
        Forbidden,
        NotAvailable,
        Server(503),
        LoginUnavailable,
        Timeout,
        Offline,
        Tls,
        Malformed("x"),
        TooLarge,
        Blocked("y"),
    ] {
        assert_eq!(
            e.to_string(),
            brain_client::cc_client::message_of(e.code()),
            "{e:?}"
        );
        assert!(want.iter().any(|(c, _)| c == e.code()), "{e:?}");
        assert!(
            !e.to_string().contains("503") && !e.to_string().contains('x'),
            "no detail in the text"
        );
    }
}
