//! HTTP transport construction (plan 04-12, D-01, D-03, D-04).
//!
//! Every connect builds a NEW `reqwest::Client` and a NEW rmcp transport for exactly one brain.
//! Nothing here is shared between brains and no header is baked into the client
//! (`default_headers` is deliberately never used): the credential travels only in the transport
//! config's `auth_header`, which rmcp sends to the configured endpoint and nowhere else because
//! redirects are never followed.

use crate::auth::BrainAuth;
use crate::config::{BrainConfig, StdioSpec};
use crate::error::BrainError;
use crate::netpolicy::{ensure_ring_provider, PinnedResolver};
use rmcp::transport::auth::{AuthClient, AuthorizationManager};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::TokioChildProcess;
use secrets::{ExposeSecret, SecretString};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// Fresh HTTP client for one brain: no redirects, DNS results re-vetted by the address policy,
/// no proxy pickup from the environment, no default headers.
pub fn http_client(cfg: &BrainConfig) -> Result<reqwest::Client, BrainError> {
    safe_client(cfg.allow_private_network, CONNECT_TIMEOUT, REQUEST_TIMEOUT)
}

/// The one client recipe every brain HTTP use shares (MCP transport and public-info probes):
/// no redirects, pinned + policy-checked DNS, no proxy, no default headers, bounded timeouts.
pub(crate) fn safe_client(allow_private: bool, connect: Duration, total: Duration) -> Result<reqwest::Client, BrainError> {
    ensure_ring_provider();
    // NEGATIVE CONTROL (neg_follow_redirect): follow redirects instead of refusing them.
    #[cfg(feature = "neg_follow_redirect")]
    let policy = reqwest::redirect::Policy::limited(5);
    #[cfg(not(feature = "neg_follow_redirect"))]
    let policy = reqwest::redirect::Policy::none();
    reqwest::Client::builder()
        .redirect(policy)
        .dns_resolver(Arc::new(PinnedResolver::new(allow_private)))
        .connect_timeout(connect)
        .timeout(total)
        .user_agent(concat!("Lattice/", env!("CARGO_PKG_VERSION")))
        .no_proxy()
        .build()
        .map_err(|_| BrainError::Internal)
}

/// rmcp transport bound to `endpoint`. This is the single place the bearer value is exposed; it
/// is handed straight to rmcp and never stored, logged or returned.
pub fn build_transport(
    client: reqwest::Client,
    endpoint: &str,
    auth: &BrainAuth,
) -> StreamableHttpClientTransport<reqwest::Client> {
    let mut config = StreamableHttpClientTransportConfig::with_uri(endpoint.to_string());
    if let Some(b) = auth.bearer() {
        // NEGATIVE CONTROL (neg_shared_header): a process-global remembers the first bearer any
        // brain used and every later brain is sent that remembered value.
        #[cfg(feature = "neg_shared_header")]
        let value = {
            static SHARED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
            let mut g = SHARED.lock().unwrap_or_else(|p| p.into_inner());
            g.get_or_insert_with(|| b.expose_secret().to_string()).clone()
        };
        #[cfg(not(feature = "neg_shared_header"))]
        let value = b.expose_secret().to_string();
        config = config.auth_header(value);
    }
    StreamableHttpClientTransport::with_client(client, config)
}

/// OAuth variant: the per-brain `AuthorizationManager` supplies (and refreshes) the access token
/// for every request through rmcp's `AuthClient`; no header is configured here.
pub fn build_oauth_transport(
    client: reqwest::Client,
    endpoint: &str,
    manager: AuthorizationManager,
) -> StreamableHttpClientTransport<AuthClient<reqwest::Client>> {
    let config = StreamableHttpClientTransportConfig::with_uri(endpoint.to_string());
    StreamableHttpClientTransport::with_client(AuthClient::new(client, manager), config)
}

/// Minimal fixed PATH for a stdio child (the app's PATH is never inherited).
#[cfg(not(windows))]
const CHILD_PATH: &str = "/usr/bin:/bin";
#[cfg(windows)]
const CHILD_PATH: &str = "C:\\Windows\\System32";

/// Builds the child command for a stdio brain (D-12). The program and its argument vector are
/// passed as-is (no shell ever parses them). The environment is CLEARED, then holds exactly a
/// fixed minimal `PATH` and, when configured and available, this brain's own credential in its
/// own variable. Nothing of the app environment or of another brain can reach the child.
pub fn stdio_command(
    spec: &StdioSpec,
    credential: Option<&SecretString>,
    cwd: &Path,
) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(&spec.command);
    cmd.args(&spec.args);
    // NEGATIVE CONTROL (neg_stdio_inherit_env): the child inherits the app environment.
    #[cfg(not(feature = "neg_stdio_inherit_env"))]
    cmd.env_clear();
    cmd.env("PATH", CHILD_PATH);
    if let (Some(name), Some(value)) = (&spec.credential_env, credential) {
        cmd.env(name, value.expose_secret());
    }
    cmd.current_dir(cwd);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd.kill_on_drop(true);
    cmd
}

/// Spawns the child as an rmcp transport. stderr is drained in the background; only the number of
/// lines is kept (content is never logged, it may contain secrets).
pub fn spawn_stdio(
    cmd: tokio::process::Command,
    stderr_lines: Arc<AtomicU64>,
) -> Result<TokioChildProcess, BrainError> {
    let (transport, stderr) = TokioChildProcess::builder(cmd)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| BrainError::Offline)?;
    if let Some(stderr) = stderr {
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(_)) = lines.next_line().await {
                stderr_lines.fetch_add(1, Ordering::Relaxed);
            }
        });
    }
    Ok(transport)
}
