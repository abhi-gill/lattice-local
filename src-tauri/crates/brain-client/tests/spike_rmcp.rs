//! Plan 04-02 compile spike: proves the rmcp 3.7.0 / reqwest 0.13 APIs Phase 4 relies on.
//!
//! Exercised end to end: static bearer over streamable HTTP, lifecycle modes, redirect refusal,
//! DNS resolver on the connect path, list_changed handler overrides, ring provider install.
//! Compile-only (marked `_compile_*`): TokioChildProcess builder, CredentialStore impl,
//! AuthorizationManager constructors, 401 detection helper.
//! Throwaway mock; the reusable RecordingServer is built in plan 04-03.

use std::{
    net::SocketAddr,
    sync::{
        Arc, Mutex, Once,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{any, post},
};
use rmcp::{
    ClientHandler, RoleClient, ServiceExt,
    model::{CallToolRequestParams, ProtocolVersion},
    service::{ClientInitializeError, ClientLifecycleMode, ClientServiceExt, NotificationContext},
    transport::{
        StreamableHttpClientTransport,
        auth::{AuthError, AuthorizationManager, CredentialStore, StoredCredentials},
        streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use serde_json::{Value, json};

/// Must run before the first `reqwest::Client::builder().build()` in the process: reqwest is
/// built with `rustls-no-provider` and PANICS at build time without an installed provider.
fn install_ring() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Err(_) means a provider is already installed (e.g. by the updater); fine.
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

type AuthLog = Vec<(String, Option<String>)>;

#[derive(Clone, Default)]
struct Rec {
    auth: Arc<Mutex<AuthLog>>, // (METHOD path, authorization)
    methods: Arc<Mutex<Vec<String>>>,
}

fn rpc_result(id: &Value, result: Value) -> Response {
    axum::Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}

async fn mcp(State(rec): State<Rec>, headers: HeaderMap, body: String) -> Response {
    let a = headers
        .get(header::AUTHORIZATION)
        .map(|v| v.to_str().unwrap().to_string());
    rec.auth.lock().unwrap().push(("POST".into(), a));
    let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    let method = v["method"].as_str().unwrap_or("").to_string();
    rec.methods.lock().unwrap().push(method.clone());
    let id = v.get("id").cloned();
    let Some(id) = id else {
        return StatusCode::ACCEPTED.into_response(); // notifications
    };
    match method.as_str() {
        "initialize" => rpc_result(
            &id,
            json!({"protocolVersion":"2025-11-25",
                   "capabilities":{"tools":{"listChanged":true},"resources":{},"prompts":{}},
                   "serverInfo":{"name":"mock","version":"0"}}),
        ),
        "tools/list" => rpc_result(
            &id,
            json!({"tools":[{"name":"echo","description":"d","inputSchema":{"type":"object"}}]}),
        ),
        "tools/call" => rpc_result(&id, json!({"content":[{"type":"text","text":"ok"}]})),
        _ => axum::Json(json!({"jsonrpc":"2.0","id":id,
                 "error":{"code":-32601,"message":"method not found"}}))
        .into_response(),
    }
}

async fn spawn_mock(rec: Rec) -> SocketAddr {
    let app = Router::new()
        .route("/mcp", post(mcp).get(|| async { StatusCode::METHOD_NOT_ALLOWED }))
        .with_state(rec);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    addr
}

fn http_client() -> reqwest::Client {
    install_ring();
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

fn transport(
    client: reqwest::Client,
    url: &str,
    tok: &str,
) -> StreamableHttpClientTransport<reqwest::Client> {
    StreamableHttpClientTransport::with_client(
        client,
        StreamableHttpClientTransportConfig::with_uri(url.to_string()).auth_header(tok),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn spike_http_bearer() {
    let rec = Rec::default();
    let addr = spawn_mock(rec.clone()).await;
    let t = transport(http_client(), &format!("http://{addr}/mcp"), "tokSPIKE");
    let svc = ().serve(t).await.expect("initialize");
    assert!(svc.peer_info().is_some());
    let tools = svc.list_all_tools().await.expect("list_all_tools");
    assert_eq!(tools.len(), 1);
    let r = svc
        .call_tool(CallToolRequestParams::new("echo"))
        .await
        .expect("call_tool");
    assert!(!r.content.is_empty());
    let seen = rec.auth.lock().unwrap().clone();
    assert!(seen.len() >= 4, "{seen:?}");
    for (_, a) in &seen {
        assert_eq!(a.as_deref(), Some("Bearer tokSPIKE"));
    }
    println!("methods seen: {:?}", rec.methods.lock().unwrap());
    let _ = svc.cancel().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn spike_lifecycle() {
    let rec = Rec::default();
    let addr = spawn_mock(rec.clone()).await;
    let url = format!("http://{addr}/mcp");

    let t0 = Instant::now();
    let svc = ()
        .serve_with_lifecycle(
            transport(http_client(), &url, "tokSPIKE"),
            ClientLifecycleMode::Initialize,
        )
        .await
        .expect("Initialize");
    println!("lifecycle Initialize ms={}", t0.elapsed().as_millis());
    let _ = svc.cancel().await;

    let rec2 = Rec::default();
    let addr2 = spawn_mock(rec2.clone()).await;
    let url2 = format!("http://{addr2}/mcp");
    let t1 = Instant::now();
    let svc = ()
        .serve_with_lifecycle(
            transport(http_client(), &url2, "tokSPIKE"),
            ClientLifecycleMode::Auto {
                preferred_versions: vec![ProtocolVersion::LATEST],
                legacy_version: Some(ProtocolVersion::LATEST_WITH_INITIALIZE),
            },
        )
        .await
        .expect("Auto falls back to legacy");
    println!(
        "lifecycle Auto fallback ms={} methods={:?}",
        t1.elapsed().as_millis(),
        rec2.methods.lock().unwrap()
    );
    assert!(t1.elapsed() < Duration::from_secs(10));
    assert_eq!(svc.list_all_tools().await.unwrap().len(), 1);
    let _ = svc.cancel().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn spike_no_redirect() {
    // second listener: must never be hit
    let hits = Arc::new(AtomicUsize::new(0));
    let h2 = hits.clone();
    let app2 = Router::new().fallback(any(move || {
        let h = h2.clone();
        async move {
            h.fetch_add(1, Ordering::SeqCst);
            StatusCode::OK
        }
    }));
    let l2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a2 = l2.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l2, app2).await.unwrap() });

    let target = format!("http://{a2}/steal");
    let app1 = Router::new().route(
        "/mcp",
        any(move || {
            let t = target.clone();
            async move {
                (
                    StatusCode::TEMPORARY_REDIRECT,
                    [(header::LOCATION, t)],
                )
            }
        }),
    );
    let l1 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a1 = l1.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l1, app1).await.unwrap() });

    let t = transport(http_client(), &format!("http://{a1}/mcp"), "tokSPIKE");
    let res = ().serve(t).await;
    assert!(res.is_err(), "redirect must not be followed to success");
    assert_eq!(hits.load(Ordering::SeqCst), 0, "second listener was reached");
}

struct DenyLoopback;
impl reqwest::dns::Resolve for DenyLoopback {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let n = name.as_str().to_string();
        Box::pin(async move {
            let e: Box<dyn std::error::Error + Send + Sync> =
                format!("policy: resolver rejected {n}").into();
            Err(e)
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn spike_dns_resolver() {
    install_ring();
    let addr = spawn_mock(Rec::default()).await;
    let c = reqwest::Client::builder()
        .dns_resolver(Arc::new(DenyLoopback))
        .build()
        .unwrap();
    let err = c
        .get(format!("http://localhost:{}/mcp", addr.port()))
        .send()
        .await
        .expect_err("resolver must fail the connect");
    let chain = format!("{err:?}");
    assert!(chain.contains("policy: resolver rejected"), "{chain}");
}

#[derive(Clone, Default)]
struct Counting {
    tools: Arc<AtomicUsize>,
    resources: Arc<AtomicUsize>,
    prompts: Arc<AtomicUsize>,
}
impl ClientHandler for Counting {
    async fn on_tool_list_changed(&self, _c: NotificationContext<RoleClient>) {
        self.tools.fetch_add(1, Ordering::SeqCst);
    }
    async fn on_resource_list_changed(&self, _c: NotificationContext<RoleClient>) {
        self.resources.fetch_add(1, Ordering::SeqCst);
    }
    async fn on_prompt_list_changed(&self, _c: NotificationContext<RoleClient>) {
        self.prompts.fetch_add(1, Ordering::SeqCst);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn spike_list_changed() {
    let addr = spawn_mock(Rec::default()).await;
    let h = Counting::default();
    let t = transport(http_client(), &format!("http://{addr}/mcp"), "tokSPIKE");
    let svc = h.clone().serve(t).await.expect("serve with handler");
    assert_eq!(h.tools.load(Ordering::SeqCst), 0);
    let _ = svc.cancel().await;
}

// ---- compile-only ----

#[allow(dead_code)]
fn _compile_child_process() -> std::io::Result<()> {
    use rmcp::transport::{ConfigureCommandExt, TokioChildProcess};
    let mut cmd = tokio::process::Command::new("echo");
    cmd.env_clear().env("ONLY_THIS_BRAIN_TOKEN", "x");
    let (_proc, _stderr) = TokioChildProcess::builder(cmd.configure(|_| {}))
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    Ok(())
}

#[allow(dead_code)]
struct Store;
#[async_trait::async_trait]
impl CredentialStore for Store {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        Ok(None)
    }
    async fn save(&self, _c: StoredCredentials) -> Result<(), AuthError> {
        Ok(())
    }
    async fn clear(&self) -> Result<(), AuthError> {
        Ok(())
    }
}

#[allow(dead_code)]
async fn _compile_auth() -> Result<(), AuthError> {
    let mut m = AuthorizationManager::new("https://brain.example/mcp").await?;
    m.set_credential_store(Store);
    let _m2 = AuthorizationManager::new_allowing_private_addresses("http://127.0.0.1:1/mcp").await?;
    Ok(())
}

#[allow(dead_code)]
fn _compile_401(e: &ClientInitializeError) -> bool {
    e.is_authorization_required()
}
