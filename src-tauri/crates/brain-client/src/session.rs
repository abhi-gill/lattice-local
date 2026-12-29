//! Per-brain MCP session over rmcp (plan 04-12). One `BrainSession` talks to exactly one brain.
//!
//! Errors are mapped to sanitized `BrainError`s: no server text, URL or header ever propagates.

use crate::auth::BrainAuth;
use crate::caps::resolve_slots;
use crate::config::{BrainConfig, Lifecycle, Transport};
use crate::error::BrainError;
use crate::netpolicy::validate_endpoint;
use crate::preset::Preset;
use crate::transport::{build_oauth_transport, build_transport, http_client, spawn_stdio, stdio_command};
use crate::types::{CapabilityProfile, PromptInfo, ResourceInfo, ToolInfo};
use serde::{Deserialize, Serialize};
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, GetPromptRequestParams,
    Implementation, JsonObject, PaginatedRequestParams, ProtocolVersion, ReadResourceRequestParams,
};
use rmcp::service::{
    ClientInitializeError, ClientLifecycleMode, ClientServiceExt, NotificationContext, RunningService,
    ServiceError,
};
use rmcp::{ClientHandler, RoleClient};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

/// Upper bound for the whole connect (handshake included). The rmcp Auto lifecycle's own 10 s
/// discover timeout does not bound a server that never answers (04-SPIKE addendum), so the
/// connect carries its own timeout.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// Per-list caps and limits applied to everything a server tells us (untrusted input, T-04-13-2).
pub const MAX_ITEMS: usize = 500;
pub const MAX_DESCRIPTION_CHARS: usize = 2000;
const MAX_NAME_CHARS: usize = 256;
const MAX_SCHEMA_BYTES: usize = 64 * 1024;
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
/// Quiet period after a list_changed notification before rediscovering.
pub const REDISCOVER_DEBOUNCE: Duration = Duration::from_millis(300);

/// What a server exposes, sanitized and capped. Slots are NOT part of it: they are always
/// re-resolved against the current config (overrides change independently of discovery).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RawCaps {
    pub tools: Vec<ToolInfo>,
    pub resources: Vec<ResourceInfo>,
    pub prompts: Vec<PromptInfo>,
}

impl RawCaps {
    pub fn into_profile(self, cfg: &BrainConfig, preset: Option<&Preset>) -> CapabilityProfile {
        let slots = resolve_slots(cfg, preset, &self.tools, &self.resources, &self.prompts);
        CapabilityProfile { brain_id: cfg.id.clone(), tools: self.tools, resources: self.resources, prompts: self.prompts, slots }
    }
}

fn hostile(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}'
                | '\u{061C}' | '\u{FEFF}'
        )
}

/// Removes control and bidi characters and truncates to `max` characters. With `keep_ws`
/// newlines and tabs survive (descriptions); identifiers never keep them.
pub fn scrub_text(s: &str, max: usize, keep_ws: bool) -> String {
    s.chars().filter(|c| !hostile(*c) || (keep_ws && matches!(c, '\n' | '\t'))).take(max).collect()
}

/// A usable identifier is unchanged by scrubbing and within bounds; anything else is dropped
/// (a renamed tool could not be called by its real name anyway).
fn clean_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= MAX_NAME_CHARS && scrub_text(s, MAX_NAME_CHARS, false) == s
}

fn clean_desc(d: Option<String>) -> Option<String> {
    d.map(|d| scrub_text(&d, MAX_DESCRIPTION_CHARS, true))
}

/// Invoked when the server announces that its tool/resource/prompt lists changed.
pub type ChangeCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Default)]
pub struct SessionHandler {
    on_change: Option<ChangeCallback>,
}

impl SessionHandler {
    fn changed(&self) {
        if let Some(f) = &self.on_change {
            f();
        }
    }
}

impl ClientHandler for SessionHandler {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new("lattice", env!("CARGO_PKG_VERSION")),
        )
    }

    async fn on_tool_list_changed(&self, _c: NotificationContext<RoleClient>) {
        self.changed();
    }

    async fn on_resource_list_changed(&self, _c: NotificationContext<RoleClient>) {
        self.changed();
    }

    async fn on_prompt_list_changed(&self, _c: NotificationContext<RoleClient>) {
        self.changed();
    }
}

pub type ChangeReceiver = tokio::sync::mpsc::Receiver<()>;

/// Callback plus receiver: the callback (handed to `connect_with`) wakes the receiver.
pub fn change_channel() -> (ChangeCallback, ChangeReceiver) {
    let (tx, rx) = tokio::sync::mpsc::channel::<()>(8);
    let cb: ChangeCallback = Arc::new(move || {
        let _ = tx.try_send(());
    });
    (cb, rx)
}

/// Rediscovers (debounced) on each wake-up of `rx` while the session is alive and hands the result
/// to `on_caps`. Ends when the session is dropped or the channel closes. Must run inside a tokio runtime.
pub fn watch_changes(
    session: Weak<BrainSession>,
    mut rx: ChangeReceiver,
    on_caps: Arc<dyn Fn(RawCaps) + Send + Sync>,
) {
    tokio::spawn(async move {
        while rx.recv().await.is_some() {
            tokio::time::sleep(REDISCOVER_DEBOUNCE).await;
            while rx.try_recv().is_ok() {}
            let Some(s) = session.upgrade() else { break };
            match s.discover_raw().await {
                Ok(raw) if !s.is_closed() => on_caps(raw),
                Ok(_) => break,
                Err(_) => tracing::warn!("capability rediscovery failed"),
            }
        }
    });
}

pub struct BrainSession {
    service: RunningService<RoleClient, SessionHandler>,
    pub protocol: Option<String>,
    pub tools_cap: bool,
    pub resources_cap: bool,
    pub prompts_cap: bool,
    /// OS pid of a stdio child (None for http brains).
    child_pid: Option<u32>,
    stderr_lines: Arc<AtomicU64>,
}

fn lifecycle_mode(l: Option<Lifecycle>) -> ClientLifecycleMode {
    match l.unwrap_or(Lifecycle::Auto) {
        Lifecycle::Initialize => ClientLifecycleMode::Initialize,
        Lifecycle::Discover => ClientLifecycleMode::Discover { preferred_versions: vec![ProtocolVersion::LATEST] },
        Lifecycle::Auto => ClientLifecycleMode::Auto {
            preferred_versions: vec![ProtocolVersion::LATEST],
            legacy_version: Some(ProtocolVersion::LATEST_WITH_INITIALIZE),
        },
    }
}

/// True when a resolver policy block is anywhere in the error chain (internal check only; the
/// text is never propagated).
fn policy_block(dbg: &str) -> bool {
    dbg.contains("endpoint_blocked") || dbg.contains("address_class")
}

pub fn map_init_error(e: &ClientInitializeError) -> BrainError {
    if e.is_authorization_required() {
        return BrainError::AuthRequired;
    }
    if policy_block(&format!("{e:?}")) {
        return BrainError::EndpointBlocked("address_class");
    }
    match e {
        ClientInitializeError::TransportError { .. }
        | ClientInitializeError::ConnectionClosed(_)
        | ClientInitializeError::LegacyFallbackFailed { .. } => BrainError::Offline,
        _ => BrainError::Internal,
    }
}

/// Walks the error source chain for rmcp's "authorization required" markers.
fn transport_auth_required(e: &(dyn std::error::Error + 'static)) -> bool {
    use rmcp::transport::auth::AuthError;
    use rmcp::transport::streamable_http_client::AuthRequiredError;
    let mut cur = Some(e);
    while let Some(c) = cur {
        if matches!(c.downcast_ref::<AuthError>(), Some(AuthError::AuthorizationRequired))
            || c.is::<AuthRequiredError>()
        {
            return true;
        }
        cur = c.source();
    }
    false
}

pub fn map_service_error(e: &ServiceError) -> BrainError {
    if policy_block(&format!("{e:?}")) {
        return BrainError::EndpointBlocked("address_class");
    }
    match e {
        ServiceError::TransportSend(t) if transport_auth_required(&*t.error) => BrainError::AuthRequired,
        ServiceError::TransportSend(_) | ServiceError::TransportClosed | ServiceError::Timeout { .. } => {
            BrainError::Offline
        }
        _ => BrainError::Internal,
    }
}

/// Like `map_service_error`, but a JSON-RPC error from the server (unknown uri / prompt) is the
/// caller's invalid input, not an internal failure.
fn read_error(e: &ServiceError) -> BrainError {
    match map_service_error(e) {
        BrainError::Internal if matches!(e, ServiceError::McpError(_)) => BrainError::Invalid("not found"),
        other => other,
    }
}

impl BrainSession {
    pub async fn connect(cfg: &BrainConfig, auth: BrainAuth) -> Result<Self, BrainError> {
        Self::connect_with(cfg, auth, None, CONNECT_TIMEOUT).await
    }

    pub async fn connect_with(
        cfg: &BrainConfig,
        auth: BrainAuth,
        on_change: Option<ChangeCallback>,
        timeout: Duration,
    ) -> Result<Self, BrainError> {
        if cfg.transport != Transport::Http {
            // A stdio brain needs its working directory; callers use `connect_stdio`.
            return Err(BrainError::NotImplemented("stdio transport"));
        }
        let url = validate_endpoint(&cfg.endpoint, cfg.allow_private_network)?;
        let client = http_client(cfg)?;
        let handler = SessionHandler { on_change };
        let mode = lifecycle_mode(cfg.lifecycle);
        let lines = Arc::new(AtomicU64::new(0));
        match auth {
            // An OAuth brain without an attached manager has not signed in.
            BrainAuth::OAuth(None) => Err(BrainError::AuthRequired),
            BrainAuth::OAuth(Some(manager)) => {
                let transport = build_oauth_transport(client, url.as_str(), *manager);
                let fut = handler.serve_with_lifecycle(transport, mode);
                Self::finish(fut, timeout, None, lines).await
            }
            auth => {
                let transport = build_transport(client, url.as_str(), &auth);
                drop(auth);
                let fut = handler.serve_with_lifecycle(transport, mode);
                Self::finish(fut, timeout, None, lines).await
            }
        }
    }

    /// Connects a stdio brain: spawns the configured program (argument vector, cleared env, only
    /// this brain's credential in its own variable) in `cwd` and runs the same handshake as http.
    /// The child is killed when the session closes or drops.
    pub async fn connect_stdio(
        cfg: &BrainConfig,
        auth: BrainAuth,
        cwd: &Path,
        on_change: Option<ChangeCallback>,
        timeout: Duration,
    ) -> Result<Self, BrainError> {
        let spec = match (&cfg.transport, &cfg.stdio) {
            (Transport::Stdio, Some(s)) => s,
            _ => return Err(BrainError::Invalid("not a stdio brain")),
        };
        spec.validate()?;
        std::fs::create_dir_all(cwd).map_err(|_| BrainError::Internal)?;
        let cmd = stdio_command(spec, auth.bearer(), cwd);
        drop(auth);
        let lines = Arc::new(AtomicU64::new(0));
        let transport = spawn_stdio(cmd, lines.clone())?;
        let pid = transport.id();
        let handler = SessionHandler { on_change };
        let fut = handler.serve_with_lifecycle(transport, lifecycle_mode(cfg.lifecycle));
        Self::finish(fut, timeout, pid, lines).await
    }

    async fn finish<F>(
        fut: F,
        timeout: Duration,
        child_pid: Option<u32>,
        stderr_lines: Arc<AtomicU64>,
    ) -> Result<Self, BrainError>
    where
        F: std::future::Future<Output = Result<RunningService<RoleClient, SessionHandler>, ClientInitializeError>>,
    {
        let service = match tokio::time::timeout(timeout, fut).await {
            Err(_) => return Err(BrainError::Offline),
            Ok(Err(e)) => return Err(map_init_error(&e)),
            Ok(Ok(s)) => s,
        };
        let (protocol, tools_cap, resources_cap, prompts_cap) = match service.peer_info() {
            Some(info) => (
                serde_json::to_value(&info.protocol_version).ok().and_then(|v| v.as_str().map(str::to_string)),
                info.capabilities.tools.is_some(),
                info.capabilities.resources.is_some(),
                info.capabilities.prompts.is_some(),
            ),
            None => (None, false, false, false),
        };
        Ok(Self { service, protocol, tools_cap, resources_cap, prompts_cap, child_pid, stderr_lines })
    }

    pub fn child_pid(&self) -> Option<u32> {
        self.child_pid
    }

    /// Number of lines the stdio child wrote to stderr (content is discarded).
    pub fn stderr_line_count(&self) -> u64 {
        self.stderr_lines.load(Ordering::Relaxed)
    }

    pub async fn call_tool(&self, name: &str, args: Option<JsonObject>) -> Result<CallToolResult, BrainError> {
        let mut p = CallToolRequestParams::new(name.to_string());
        if let Some(a) = args {
            p = p.with_arguments(a);
        }
        match tokio::time::timeout(CALL_TIMEOUT, self.service.call_tool(p)).await {
            Err(_) => Err(BrainError::Offline),
            Ok(Err(e)) => Err(map_service_error(&e)),
            Ok(Ok(r)) => Ok(r),
        }
    }

    /// One page of `resources/list`. Only name/uri/description are kept, all scrubbed.
    pub async fn list_resources_page(
        &self,
        cursor: Option<String>,
    ) -> Result<(Vec<ResourceInfo>, Option<String>), BrainError> {
        let params = cursor.map(|c| PaginatedRequestParams::default().with_cursor(Some(c)));
        let r = match tokio::time::timeout(LIST_TIMEOUT, self.service.list_resources(params)).await {
            Err(_) => return Err(BrainError::Offline),
            Ok(Err(e)) => return Err(map_service_error(&e)),
            Ok(Ok(r)) => r,
        };
        let items = r
            .resources
            .iter()
            .filter(|x| clean_ident(&x.uri))
            .take(MAX_ITEMS)
            .map(|x| ResourceInfo {
                uri: x.uri.clone(),
                name: scrub_text(&x.name, MAX_NAME_CHARS, false),
                description: clean_desc(x.description.clone()),
            })
            .collect();
        Ok((items, r.next_cursor.map(|c| c.to_string())))
    }

    /// `resources/read`: the concatenated text contents; blob contents are ignored. The uri is an
    /// opaque id that came from this same brain.
    pub async fn read_resource(&self, uri: &str) -> Result<String, BrainError> {
        let p = ReadResourceRequestParams::new(uri.to_string());
        let r = match tokio::time::timeout(CALL_TIMEOUT, self.service.read_resource(p)).await {
            Err(_) => return Err(BrainError::Offline),
            Ok(Err(e)) => return Err(read_error(&e)),
            Ok(Ok(r)) => r,
        };
        let v = serde_json::to_value(&r).map_err(|_| BrainError::Internal)?;
        let texts: Vec<&str> = v["contents"]
            .as_array()
            .map(|a| a.iter().filter_map(|c| c.get("text").and_then(|t| t.as_str())).collect())
            .unwrap_or_default();
        Ok(texts.join("\n"))
    }

    /// `prompts/list` (first page set, capped).
    pub async fn list_prompts(&self) -> Result<Vec<PromptInfo>, BrainError> {
        let list = match tokio::time::timeout(LIST_TIMEOUT, self.service.list_all_prompts()).await {
            Err(_) => return Err(BrainError::Offline),
            Ok(Err(e)) => return Err(map_service_error(&e)),
            Ok(Ok(l)) => l,
        };
        Ok(list
            .into_iter()
            .filter(|p| clean_ident(&p.name))
            .take(MAX_ITEMS)
            .map(|p| PromptInfo { name: p.name.clone(), description: clean_desc(p.description.clone()) })
            .collect())
    }

    /// `prompts/get` WITHOUT arguments (display-only: the text goes to the UI, never back to a
    /// brain and is never executed).
    pub async fn get_prompt(&self, name: &str) -> Result<String, BrainError> {
        let p = GetPromptRequestParams::new(name.to_string());
        let r = match tokio::time::timeout(CALL_TIMEOUT, self.service.get_prompt(p)).await {
            Err(_) => return Err(BrainError::Offline),
            Ok(Err(e)) => return Err(read_error(&e)),
            Ok(Ok(r)) => r,
        };
        let v = serde_json::to_value(&r).map_err(|_| BrainError::Internal)?;
        let texts: Vec<&str> = v["messages"]
            .as_array()
            .map(|a| a.iter().filter_map(|m| m["content"].get("text").and_then(|t| t.as_str())).collect())
            .unwrap_or_default();
        Ok(texts.join("\n"))
    }

    /// Number of tools the server lists (used by test-connection; names are not exposed).
    pub async fn tool_count(&self) -> Result<usize, BrainError> {
        match tokio::time::timeout(CALL_TIMEOUT, self.service.list_all_tools()).await {
            Err(_) => Err(BrainError::Offline),
            Ok(Err(e)) => Err(map_service_error(&e)),
            Ok(Ok(t)) => Ok(t.len()),
        }
    }

    /// Lists tools / resources / prompts, but only for the capabilities the server declared in
    /// its initialize result. A failing tools list is fatal; resources and prompts are tolerated.
    pub async fn discover_raw(&self) -> Result<RawCaps, BrainError> {
        let mut caps = RawCaps::default();
        if self.tools_cap {
            let list = match tokio::time::timeout(LIST_TIMEOUT, self.service.list_all_tools()).await {
                Err(_) => return Err(BrainError::Offline),
                Ok(Err(e)) => return Err(map_service_error(&e)),
                Ok(Ok(l)) => l,
            };
            for t in list.into_iter().filter(|t| clean_ident(&t.name)).take(MAX_ITEMS) {
                let schema = serde_json::Value::Object((*t.input_schema).clone());
                let too_big = serde_json::to_vec(&schema).map(|b| b.len() > MAX_SCHEMA_BYTES).unwrap_or(true);
                caps.tools.push(ToolInfo {
                    name: t.name.to_string(),
                    description: clean_desc(t.description.map(|d| d.to_string())),
                    input_schema: if too_big { serde_json::json!({"type":"object"}) } else { schema },
                    read_only_hint: t.annotations.and_then(|a| a.read_only_hint),
                });
            }
        }
        if self.resources_cap {
            if let Ok(Ok(list)) = tokio::time::timeout(LIST_TIMEOUT, self.service.list_all_resources()).await {
                for r in list.into_iter().filter(|r| clean_ident(&r.uri)).take(MAX_ITEMS) {
                    caps.resources.push(ResourceInfo {
                        uri: r.uri.clone(),
                        name: scrub_text(&r.name, MAX_NAME_CHARS, false),
                        description: clean_desc(r.description.clone()),
                    });
                }
            }
        }
        if self.prompts_cap {
            if let Ok(Ok(list)) = tokio::time::timeout(LIST_TIMEOUT, self.service.list_all_prompts()).await {
                for p in list.into_iter().filter(|p| clean_ident(&p.name)).take(MAX_ITEMS) {
                    caps.prompts.push(PromptInfo { name: p.name.clone(), description: clean_desc(p.description.clone()) });
                }
            }
        }
        tracing::debug!(
            tools = caps.tools.len(),
            resources = caps.resources.len(),
            prompts = caps.prompts.len(),
            "capabilities discovered"
        );
        Ok(caps)
    }

    /// Discovery plus slot resolution (override > preset > heuristic > fallback > none).
    pub async fn discover(&self, cfg: &BrainConfig, preset: Option<&Preset>) -> Result<CapabilityProfile, BrainError> {
        Ok(self.discover_raw().await?.into_profile(cfg, preset))
    }

    pub fn is_closed(&self) -> bool {
        self.service.is_closed()
    }

    /// Stops the session; safe to call on a shared handle.
    pub fn close(&self) {
        self.service.cancellation_token().cancel();
    }
}

impl Drop for BrainSession {
    fn drop(&mut self) {
        self.close();
    }
}
