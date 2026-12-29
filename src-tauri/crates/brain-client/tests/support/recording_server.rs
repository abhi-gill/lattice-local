//! Wire-level recording MCP mock server (plan 04-03). Isolation oracle for BRAIN-11.
//!
//! The axum handler records the RAW request (method, path, query, every header with its
//! unmodified value, body) before any knob is applied, so assertions never rely on client logs.
//!
//! API
//! - `RecordingServer::start("gbrain-capabilities")` / `start_named(name, fixture)`; `.url` is `http://127.0.0.1:PORT/mcp`.
//! - `.log()` -> `Vec<Recorded>`; `.calls()` -> `Vec<(tool, arguments)>`; `.clear_log()`;
//!   `.methods()` -> JSON-RPC methods seen; `Recorded::header(name)`.
//! - Knobs (all `&self`, runtime-changeable): `require_bearer(tok)`, `respond_307_to(url)`,
//!   `set_down(bool)`, `slow(ms)`, `dedup_by_request_id(bool)`, `tool_error(name)`,
//!   `degraded_notice(bool)`, `notify_list_changed()`, `set_discover(DiscoverMode)`,
//!   `swap_capabilities(fixture)` (replaces tools/resources/prompts at runtime), `enable_sse()`
//!   (initialize returns an `Mcp-Session-Id`; GET becomes a live SSE stream that carries
//!   `notifications/{tools,resources,prompts}/list_changed` when `notify_list_changed()` runs).
//! - OAuth mode (04-25): `enable_oauth(expires_in_secs)` turns the server into protected resource +
//!   authorization server (`/.well-known/*`, `/register`, `/authorize` 302 with code+state, `/token`
//!   for authorization_code and refresh_token grants). Tokens are `access_<name>_<n>` /
//!   `refresh_<name>_<n>`; `/mcp` then requires an issued access token (401 + resource_metadata
//!   challenge otherwise). Observers: `oauth_grants()`, `issued_access_tokens()`, `oauth_registrations()`.
//! - Counters: `dedup_hits()`, `list_changed_count()`.
//! - `DiscoverMode`: `MethodNotFound` (default, JSON-RPC -32601), `HttpStatus(u16)` (HTTP error for
//!   `server/discover`), `Hang` (never answers; Auto lifecycle pays its fixed 10 s timeout).
//! - Notifications get 202; GET answers 405 (except the public `GET /health` JSON document, which
//!   honours `set_down` and `respond_307_to` but needs no credential); unknown JSON-RPC methods get -32601.
//! - Dropping the server aborts its serve task.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::any,
};
use serde_json::{Value, json};

/// One captured request, exactly as received at the socket.
#[derive(Clone, Debug)]
pub struct Recorded {
    pub method: String,
    pub path: String,
    pub query: String,
    /// Header name (lowercase, as hyper yields it) and RAW value.
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub at_ms: u128,
}

impl Recorded {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn authorization(&self) -> Option<&str> {
        self.header("authorization")
    }

    pub fn rpc_method(&self) -> Option<String> {
        serde_json::from_str::<Value>(&self.body)
            .ok()
            .and_then(|v| v["method"].as_str().map(str::to_string))
    }
}

#[derive(Clone, Debug, Default)]
pub enum DiscoverMode {
    #[default]
    MethodNotFound,
    HttpStatus(u16),
    Hang,
}

#[derive(Default)]
struct Knobs {
    bearer: Option<String>,
    redirect: Option<String>,
    down: bool,
    slow_ms: u64,
    dedup: bool,
    tool_errors: HashSet<String>,
    degraded: bool,
    discover: DiscoverMode,
    sse: bool,
}

/// OAuth mock state (see `enable_oauth`).
#[derive(Default)]
struct OAuthMock {
    on: bool,
    expires_in: u64,
    seq: u64,
    codes: HashSet<String>,
    access: Vec<String>,
    refresh: HashSet<String>,
    grants: Vec<String>,
    registrations: usize,
}

struct Shared {
    name: String,
    fixture: Mutex<Value>,
    sse_tx: tokio::sync::broadcast::Sender<String>,
    start: Instant,
    log: Mutex<Vec<Recorded>>,
    knobs: Mutex<Knobs>,
    oauth: Mutex<OAuthMock>,
    base: String,
    dedup_cache: Mutex<HashMap<String, Value>>,
    dedup_hits: AtomicUsize,
    list_changed: AtomicUsize,
}

pub struct RecordingServer {
    pub name: String,
    pub url: String,
    pub port: u16,
    shared: Arc<Shared>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for RecordingServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn fixtures_dir() -> PathBuf {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    loop {
        let cand = dir.join("fixtures").join("brain");
        if cand.is_dir() {
            return cand;
        }
        if !dir.pop() {
            panic!("fixtures/brain not found above {}", env!("CARGO_MANIFEST_DIR"));
        }
    }
}

fn load_fixture(name: &str) -> Value {
    let file = if name.ends_with(".json") {
        name.to_string()
    } else {
        format!("{name}.json")
    };
    let path = fixtures_dir().join(file);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).expect("fixture is valid JSON")
}

impl RecordingServer {
    /// Server whose `name` equals the fixture name.
    pub async fn start(fixture: &str) -> Self {
        Self::start_named(fixture, fixture).await
    }

    pub async fn start_named(name: &str, fixture: &str) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let shared = Arc::new(Shared {
            base: format!("http://{addr}"),
            oauth: Mutex::new(OAuthMock::default()),
            name: name.to_string(),
            fixture: Mutex::new(load_fixture(fixture)),
            sse_tx: tokio::sync::broadcast::channel(16).0,
            start: Instant::now(),
            log: Mutex::new(vec![]),
            knobs: Mutex::new(Knobs::default()),
            dedup_cache: Mutex::new(HashMap::new()),
            dedup_hits: AtomicUsize::new(0),
            list_changed: AtomicUsize::new(0),
        });
        let app = Router::new().fallback(any(handle)).with_state(shared.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self {
            name: name.to_string(),
            url: format!("http://{addr}/mcp"),
            port: addr.port(),
            shared,
            task,
        }
    }

    pub fn log(&self) -> Vec<Recorded> {
        self.shared.log.lock().unwrap().clone()
    }

    pub fn clear_log(&self) {
        self.shared.log.lock().unwrap().clear();
    }

    /// JSON-RPC methods seen, in order (requests with no parsable method are skipped).
    pub fn methods(&self) -> Vec<String> {
        self.log().iter().filter_map(Recorded::rpc_method).collect()
    }

    /// Parsed `tools/call` records as `(tool, arguments)`.
    pub fn calls(&self) -> Vec<(String, Value)> {
        self.log()
            .iter()
            .filter_map(|r| {
                let v: Value = serde_json::from_str(&r.body).ok()?;
                if v["method"] != "tools/call" {
                    return None;
                }
                Some((
                    v["params"]["name"].as_str()?.to_string(),
                    v["params"]["arguments"].clone(),
                ))
            })
            .collect()
    }

    pub fn require_bearer(&self, tok: &str) {
        self.shared.knobs.lock().unwrap().bearer = Some(tok.to_string());
    }
    pub fn respond_307_to(&self, url: &str) {
        self.shared.knobs.lock().unwrap().redirect = Some(url.to_string());
    }
    pub fn set_down(&self, down: bool) {
        self.shared.knobs.lock().unwrap().down = down;
    }
    pub fn slow(&self, ms: u64) {
        self.shared.knobs.lock().unwrap().slow_ms = ms;
    }
    pub fn dedup_by_request_id(&self, on: bool) {
        self.shared.knobs.lock().unwrap().dedup = on;
    }
    pub fn tool_error(&self, tool: &str) {
        self.shared.knobs.lock().unwrap().tool_errors.insert(tool.to_string());
    }
    pub fn degraded_notice(&self, on: bool) {
        self.shared.knobs.lock().unwrap().degraded = on;
    }
    pub fn set_discover(&self, mode: DiscoverMode) {
        self.shared.knobs.lock().unwrap().discover = mode;
    }
    /// Counts the call and, when `enable_sse()` is on, pushes a tools/resources/prompts
    /// `list_changed` notification down every open SSE stream.
    pub fn notify_list_changed(&self) {
        self.shared.list_changed.fetch_add(1, Ordering::SeqCst);
        for m in ["tools", "resources", "prompts"] {
            let _ = self.shared.sse_tx.send(
                json!({"jsonrpc":"2.0","method":format!("notifications/{m}/list_changed")}).to_string(),
            );
        }
    }
    /// Replaces the served tools/resources/prompts with another fixture (takes effect on the next request).
    pub fn swap_capabilities(&self, fixture: &str) {
        *self.shared.fixture.lock().unwrap() = load_fixture(fixture);
    }
    /// Session-id + live SSE GET stream (set before the client connects).
    pub fn enable_sse(&self) {
        self.shared.knobs.lock().unwrap().sse = true;
    }
    /// Turns on OAuth mode; access tokens are issued with `expires_in` seconds (rmcp refreshes a
    /// token with fewer than 30 s left, so a small value forces the refresh grant).
    pub fn enable_oauth(&self, expires_in: u64) {
        let mut o = self.shared.oauth.lock().unwrap();
        o.on = true;
        o.expires_in = expires_in;
    }
    /// Grant types seen at `/token`, in order.
    pub fn oauth_grants(&self) -> Vec<String> {
        self.shared.oauth.lock().unwrap().grants.clone()
    }
    /// Every access token this server issued.
    pub fn issued_access_tokens(&self) -> Vec<String> {
        self.shared.oauth.lock().unwrap().access.clone()
    }
    /// Number of dynamic client registrations.
    pub fn oauth_registrations(&self) -> usize {
        self.shared.oauth.lock().unwrap().registrations
    }
    pub fn list_changed_count(&self) -> usize {
        self.shared.list_changed.load(Ordering::SeqCst)
    }
    pub fn dedup_hits(&self) -> usize {
        self.shared.dedup_hits.load(Ordering::SeqCst)
    }
}

fn rpc_result(id: &Value, result: Value) -> Response {
    axum::Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}

fn rpc_error(id: &Value, code: i64, message: &str) -> Response {
    axum::Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}))
        .into_response()
}

fn arr<'a>(fx: &'a Value, key: &str) -> &'a [Value] {
    fx[key].as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// First marker-like string in tool arguments (prefers `marker`, else first string value that is not a request id).
fn find_marker(args: &Value) -> String {
    if let Some(s) = args["marker"].as_str() {
        return s.to_string();
    }
    match args {
        Value::Object(m) => m
            .iter()
            .filter(|(k, _)| !matches!(k.as_str(), "request_id" | "client_request_id"))
            .find_map(|(_, v)| v.as_str().map(str::to_string))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

async fn handle(
    State(s): State<Arc<Shared>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // 1. record raw request first
    s.log.lock().unwrap().push(Recorded {
        method: method.to_string(),
        path: uri.path().to_string(),
        query: uri.query().unwrap_or("").to_string(),
        headers: headers
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
            .collect(),
        body: String::from_utf8_lossy(&body).into_owned(),
        at_ms: s.start.elapsed().as_millis(),
    });

    if let Some(resp) = oauth_route(&s, &method, &uri, &body) {
        return resp;
    }

    // 2. knobs: down, slow, 307, bearer
    let (down, slow_ms, redirect, bearer) = {
        let k = s.knobs.lock().unwrap();
        (k.down, k.slow_ms, k.redirect.clone(), k.bearer.clone())
    };
    if down {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    if slow_ms > 0 {
        tokio::time::sleep(Duration::from_millis(slow_ms)).await;
    }
    if let Some(target) = redirect {
        return (
            StatusCode::TEMPORARY_REDIRECT,
            [(header::LOCATION, HeaderValue::from_str(&target).unwrap())],
        )
            .into_response();
    }
    // Public, unauthenticated health document (brain_public_info probes it).
    if method == Method::GET && uri.path() == "/health" {
        return json_resp(json!({"status": "ok", "version": "0.0.0-test", "engine": s.name}));
    }
    if let Some(tok) = bearer {
        let want = format!("Bearer {tok}");
        let got = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok());
        if got != Some(want.as_str()) {
            return (
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"))],
            )
                .into_response();
        }
    }

    if let Some(resp) = oauth_guard(&s, &headers) {
        return resp;
    }

    if method == Method::GET && s.knobs.lock().unwrap().sse {
        let rx = s.sse_tx.subscribe();
        let stream = futures::stream::unfold(rx, |mut rx| async move {
            loop {
                match rx.recv().await {
                    Ok(m) => {
                        let ev: Result<Bytes, std::convert::Infallible> =
                            Ok(Bytes::from(format!("data: {m}\n\n")));
                        return Some((ev, rx));
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => return None,
                }
            }
        });
        return (
            [(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"))],
            axum::body::Body::from_stream(stream),
        )
            .into_response();
    }
    if method != Method::POST {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }

    // 3. JSON-RPC dispatch
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let rpc_method = v["method"].as_str().unwrap_or("").to_string();
    let Some(id) = v.get("id").cloned() else {
        return StatusCode::ACCEPTED.into_response(); // notifications
    };
    let fx_owned = s.fixture.lock().unwrap().clone();
    let fx = &fx_owned;
    let sse = s.knobs.lock().unwrap().sse;
    match rpc_method.as_str() {
        "server/discover" => {
            let mode = s.knobs.lock().unwrap().discover.clone();
            match mode {
                DiscoverMode::MethodNotFound => rpc_error(&id, -32601, "method not found"),
                DiscoverMode::HttpStatus(code) => {
                    StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR).into_response()
                }
                DiscoverMode::Hang => {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                    StatusCode::GATEWAY_TIMEOUT.into_response()
                }
            }
        }
        "initialize" => {
            let mut caps = json!({"tools":{"listChanged":true}});
            if !arr(fx, "resources").is_empty() {
                caps["resources"] = json!({"listChanged":true});
            }
            if !arr(fx, "prompts").is_empty() {
                caps["prompts"] = json!({"listChanged":true});
            }
            let info = fx["serverInfo"].clone();
            let mut resp = rpc_result(
                &id,
                json!({"protocolVersion":"2025-11-25","capabilities":caps,
                       "serverInfo": if info.is_null() { json!({"name":s.name,"version":"0"}) } else { info }}),
            );
            if sse {
                resp.headers_mut().insert("mcp-session-id", HeaderValue::from_static("mock-session"));
            }
            resp
        }
        "tools/list" => {
            let tools: Vec<Value> = arr(fx, "tools").to_vec();
            rpc_result(&id, json!({"tools":tools}))
        }
        "resources/list" => {
            let rs: Vec<Value> = arr(fx, "resources")
                .iter()
                .map(|r| json!({"uri":r["uri"],"name":r["name"],"mimeType":r["mimeType"]}))
                .collect();
            rpc_result(&id, json!({"resources":rs}))
        }
        "resources/read" => {
            let uri = v["params"]["uri"].as_str().unwrap_or("");
            match arr(fx, "resources").iter().find(|r| r["uri"] == uri) {
                Some(r) => rpc_result(
                    &id,
                    json!({"contents":[{"uri":r["uri"],"mimeType":r["mimeType"],"text":r["text"]}]}),
                ),
                None => rpc_error(&id, -32002, "resource not found"),
            }
        }
        "prompts/list" => {
            let ps: Vec<Value> = arr(fx, "prompts")
                .iter()
                .map(|p| json!({"name":p["name"],"description":p["description"]}))
                .collect();
            rpc_result(&id, json!({"prompts":ps}))
        }
        "prompts/get" => {
            let name = v["params"]["name"].as_str().unwrap_or("");
            match arr(fx, "prompts").iter().find(|p| p["name"] == name) {
                Some(p) => rpc_result(
                    &id,
                    json!({"description":p["description"],
                           "messages":[{"role":"user","content":{"type":"text","text":p["text"]}}]}),
                ),
                None => rpc_error(&id, -32602, "unknown prompt"),
            }
        }
        "tools/call" => call_tool(&s, &id, &v["params"]),
        _ => rpc_error(&id, -32601, "method not found"),
    }
}

fn call_tool(s: &Shared, id: &Value, params: &Value) -> Response {
    let tool = params["name"].as_str().unwrap_or("").to_string();
    let args = &params["arguments"];
    let (dedup, is_err, degraded) = {
        let k = s.knobs.lock().unwrap();
        (k.dedup, k.tool_errors.contains(&tool), k.degraded)
    };
    let req_id = args["request_id"]
        .as_str()
        .or_else(|| args["client_request_id"].as_str())
        .map(str::to_string);

    if let (true, Some(rid)) = (dedup, &req_id) {
        if let Some(first) = s.dedup_cache.lock().unwrap().get(rid) {
            s.dedup_hits.fetch_add(1, Ordering::SeqCst);
            return rpc_result(id, first.clone());
        }
    }

    let marker = find_marker(args);
    let mut content = vec![json!({"type":"text","text":format!("{}: {marker}", s.name)})];
    if degraded {
        content.push(json!({"type":"text","text":"[gbrain notice degraded_mode kind=degraded] results may be incomplete"}));
    }
    let mut structured = json!({"server": s.name, "tool": tool, "marker": marker});
    if tool == "search" || tool == "recall" {
        structured["rows"] = json!([
            {"server": s.name, "row": 1, "marker": marker, "id": format!("{}-1", s.name), "title": format!("{} result 1", s.name), "snippet": marker},
            {"server": s.name, "row": 2, "marker": marker, "id": format!("{}-2", s.name), "title": format!("{} result 2", s.name), "snippet": marker},
        ]);
    }
    let result = json!({"content":content,"structuredContent":structured,"isError":is_err});
    if let (true, Some(rid)) = (dedup, req_id) {
        s.dedup_cache.lock().unwrap().insert(rid, result.clone());
    }
    rpc_result(id, result)
}

// ---- OAuth mock (04-25) ---------------------------------------------------------------------

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                let h = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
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

fn json_resp(v: Value) -> Response {
    axum::Json(v).into_response()
}

/// Protected-resource + authorization-server endpoints; `None` when OAuth mode is off or the path
/// is not one of them (so `/mcp` and everything else fall through to the MCP handler).
fn oauth_route(s: &Shared, method: &Method, uri: &Uri, body: &Bytes) -> Option<Response> {
    let mut o = s.oauth.lock().unwrap();
    if !o.on {
        return None;
    }
    let base = &s.base;
    let path = uri.path();
    if path.starts_with("/.well-known/oauth-protected-resource") {
        return Some(json_resp(json!({
            "resource": format!("{base}/mcp"),
            "authorization_servers": [base],
            "bearer_methods_supported": ["header"],
        })));
    }
    if path.starts_with("/.well-known/oauth-authorization-server") || path.starts_with("/.well-known/openid-configuration") {
        return Some(json_resp(json!({
            "issuer": base,
            "authorization_endpoint": format!("{base}/authorize"),
            "token_endpoint": format!("{base}/token"),
            "registration_endpoint": format!("{base}/register"),
            "response_types_supported": ["code"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["none"],
        })));
    }
    match (method.as_str(), path) {
        ("POST", "/register") => {
            o.registrations += 1;
            let req: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
            Some(
                (
                    StatusCode::CREATED,
                    axum::Json(json!({
                        "client_id": format!("client_{}", s.name),
                        "redirect_uris": req["redirect_uris"],
                        "token_endpoint_auth_method": "none",
                        "grant_types": ["authorization_code", "refresh_token"],
                        "response_types": ["code"],
                        "client_name": req["client_name"],
                    })),
                )
                    .into_response(),
            )
        }
        ("GET", "/authorize") => {
            let q = form(uri.query().unwrap_or(""));
            let (Some(redirect), Some(state)) = (q.get("redirect_uri"), q.get("state")) else {
                return Some(StatusCode::BAD_REQUEST.into_response());
            };
            if q.get("code_challenge_method").map(String::as_str) != Some("S256") || !q.contains_key("code_challenge") {
                return Some(StatusCode::BAD_REQUEST.into_response());
            }
            o.seq += 1;
            let code = format!("code_{}_{}", s.name, o.seq);
            o.codes.insert(code.clone());
            let loc = format!("{redirect}?code={}&state={}", pct_encode(&code), pct_encode(state));
            Some((StatusCode::FOUND, [(header::LOCATION, HeaderValue::from_str(&loc).unwrap())]).into_response())
        }
        ("POST", "/token") => {
            let f = form(&String::from_utf8_lossy(body));
            let grant = f.get("grant_type").cloned().unwrap_or_default();
            o.grants.push(grant.clone());
            let ok = match grant.as_str() {
                "authorization_code" => {
                    f.get("code").is_some_and(|c| o.codes.remove(c)) && f.contains_key("code_verifier")
                }
                "refresh_token" => f.get("refresh_token").is_some_and(|r| o.refresh.contains(r)),
                _ => false,
            };
            if !ok {
                return Some((StatusCode::BAD_REQUEST, axum::Json(json!({"error":"invalid_grant"}))).into_response());
            }
            o.seq += 1;
            let access = format!("access_{}_{}", s.name, o.seq);
            let refresh = format!("refresh_{}_{}", s.name, o.seq);
            o.access.push(access.clone());
            o.refresh.insert(refresh.clone());
            Some(json_resp(json!({
                "access_token": access,
                "token_type": "Bearer",
                "expires_in": o.expires_in,
                "refresh_token": refresh,
            })))
        }
        _ => None,
    }
}

/// In OAuth mode every MCP request needs an issued access token.
fn oauth_guard(s: &Shared, headers: &HeaderMap) -> Option<Response> {
    let o = s.oauth.lock().unwrap();
    if !o.on {
        return None;
    }
    let got = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).unwrap_or("");
    let ok = got.strip_prefix("Bearer ").is_some_and(|t| o.access.iter().any(|a| a == t));
    if ok {
        return None;
    }
    let challenge = format!("Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource\"", s.base);
    Some(
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, HeaderValue::from_str(&challenge).unwrap())],
        )
            .into_response(),
    )
}
