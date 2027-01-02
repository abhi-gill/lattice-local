//! Local fleet bridge: a live, cached read of local Herdr herds under `$HOME/herd-*`.
//!
//! A background thread owns all CLI discovery and HTTP brain probes so nothing ever blocks the UI
//! thread:
//!   - every `fleet_events::cadence::FAST_EVERY` (10 s) it reads all `$HOME/herd-*` herds in
//!     parallel via `herdr agent list` and probes each herd's configured brain (local loopback HTTP
//!     or remote HTTPS);
//!   - every `SLOW_EVERY` (5 min) it runs `claude mcp get <brain_name>` off-thread per herd for the
//!     MCP connected badge.
//!
//! Zero SSH and zero VPS dependencies. Only literals plus validated names ever reach a subprocess.

use crate::alerts::AlertEngine;
use crate::collector::EventCollector;
use crate::error::AppError;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::State;

pub(crate) mod inbox;
pub(crate) mod local;
pub(crate) mod provision;
pub(crate) mod terminal;

const SLOW_EVERY: Duration = Duration::from_secs(300);
const MCP_RETRY_EVERY: Duration = Duration::from_secs(30);
const LINES_MIN: u32 = 10;
const LINES_MAX: u32 = 200;

#[derive(Debug, Clone, Copy)]
struct McpCache {
    connected: Option<bool>,
    checked_at: Instant,
    in_flight: bool,
}

/// One agent in a herd's team.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FleetAgent {
    pub name: String,
    /// idle | working | blocked | done | unknown
    pub status: String,
    pub title: String,
    pub cwd: String,
    pub pane_id: String,
}

/// The brain (MCP server) a local herd points at (local loopback or remote HTTPS).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FleetBrain {
    pub name: String,
    pub url: String,
    pub required: bool,
    pub reachable: bool,
    /// `claude mcp get` reports the brain connected. `None` until the background probe has run.
    pub mcp_connected: Option<bool>,
}

/// The local inbox a herd reads/writes (`shared`, per-herd `<herd>/state/inbox`, or named).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FleetInbox {
    pub id: String,
    pub root: String,
    /// `shared` | `herd` | `named`
    pub scope: String,
}

/// A live snapshot of one local herd.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FleetSnapshot {
    pub name: String,
    pub session: String,
    pub service_active: bool,
    pub brain: Option<FleetBrain>,
    pub agents: Vec<FleetAgent>,
    pub error: Option<String>,
    #[serde(default)]
    pub local: bool,
    #[serde(default)]
    pub local_managed: bool,
    #[serde(default)]
    pub inbox: Option<FleetInbox>,
}

/// Cached bridge state exposed to the UI.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FleetState {
    pub host: String,
    pub mode: String,
    pub attach_host: Option<String>,
    pub settings_warning: Option<String>,
    pub fleets: Vec<FleetSnapshot>,
    pub updated_at_ms: u64,
    pub refreshing: bool,
    pub last_error: Option<String>,
    #[serde(default)]
    pub local_only: bool,
}

struct Inner {
    state: Mutex<FleetState>,
    mcp: Mutex<HashMap<String, McpCache>>,
    wake: Mutex<Option<Sender<()>>>,
    manual: AtomicBool,
    alerts: Mutex<Option<Arc<AlertEngine>>>,
    collector: Mutex<Option<Arc<EventCollector>>>,
    local_meta: Mutex<HashMap<String, local::LocalHerdMeta>>,
    provision_lock: Mutex<()>,
}

/// Managed local-herd bridge state. The refresher thread starts on first use.
pub struct FleetBridge(Arc<Inner>);

impl Default for FleetBridge {
    fn default() -> Self {
        Self(Arc::new(Inner {
            state: Mutex::new(FleetState {
                mode: "local".to_string(),
                local_only: false,
                ..Default::default()
            }),
            mcp: Mutex::new(HashMap::new()),
            wake: Mutex::new(None),
            manual: AtomicBool::new(false),
            alerts: Mutex::new(None),
            collector: Mutex::new(None),
            local_meta: Mutex::new(HashMap::new()),
            provision_lock: Mutex::new(()),
        }))
    }
}

impl FleetBridge {
    fn local_meta_of(&self, name: &str) -> Option<local::LocalHerdMeta> {
        self.0.local_meta.lock().unwrap().get(name).cloned()
    }

    pub(crate) fn alerts_active(&self) -> bool {
        self.0.alerts.lock().unwrap().is_some()
    }

    pub(crate) fn set_collector(&self, collector: Option<Arc<EventCollector>>) {
        *self.0.collector.lock().unwrap() = collector;
    }

    pub(crate) fn set_alerts(&self, engine: Option<Arc<AlertEngine>>) {
        *self.0.alerts.lock().unwrap() = engine;
    }

    pub(crate) fn ensure_started(&self) {
        let mut wake = self.0.wake.lock().unwrap();
        if wake.is_some() {
            return;
        }
        let (tx, rx) = channel::<()>();
        *wake = Some(tx);
        let inner = Arc::clone(&self.0);
        std::thread::Builder::new()
            .name("fleet-bridge".into())
            .spawn(move || loop {
                refresh_read(&inner);
                match rx.recv_timeout(fleet_events::cadence::FAST_EVERY) {
                    Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            })
            .ok();
    }

    fn nudge(&self) {
        self.ensure_started();
        if let Some(tx) = self.0.wake.lock().unwrap().as_ref() {
            let _ = tx.send(());
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Herdr fleet / agent name: lowercase slug `[a-z0-9_-]`.
fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 64
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// `herdr agent list` JSON → (agents, server_running).
fn parse_agents_block(block: &str) -> (Vec<FleetAgent>, bool) {
    let v: Option<serde_json::Value> = match (block.find('{'), block.rfind('}')) {
        (Some(s), Some(e)) if e >= s => serde_json::from_str(block[s..=e].trim()).ok(),
        _ => None,
    };
    let Some(v) = v else {
        return (Vec::new(), false);
    };
    if v.get("error").is_some() {
        return (Vec::new(), false);
    }
    let Some(arr) = v
        .get("result")
        .and_then(|r| r.get("agents"))
        .and_then(|a| a.as_array())
    else {
        return (Vec::new(), false);
    };
    let agents = arr
        .iter()
        .filter_map(|a| {
            let name = a.get("name")?.as_str()?.to_string();
            let status = a
                .get("agent_status")
                .and_then(|s| s.as_str())
                .unwrap_or("unknown")
                .to_string();
            let title = a
                .get("terminal_title_stripped")
                .and_then(|s| s.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&name)
                .to_string();
            let cwd = a
                .get("foreground_cwd")
                .or_else(|| a.get("cwd"))
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string();
            let pane_id = a
                .get("pane_id")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string();
            Some(FleetAgent {
                name,
                status,
                title,
                cwd,
                pane_id,
            })
        })
        .collect();
    (agents, true)
}

fn refresh_read(inner: &Arc<Inner>) {
    let first = {
        let st = inner.state.lock().unwrap();
        st.updated_at_ms == 0 && st.last_error.is_none()
    };
    let manual = inner.manual.swap(false, Ordering::Relaxed);
    let _busy = (manual || first).then(crate::dock_icon::busy);
    inner.state.lock().unwrap().refreshing = true;

    // Pass `false` so both local loopback and remote HTTPS brains configured on local herds are probed.
    let raw_local = local::read_all_local(false);
    let empty = std::collections::HashSet::new();
    let (mut local_fleets, local_map) = local::assign_local_names(raw_local, &empty);
    *inner.local_meta.lock().unwrap() = local_map.clone();

    let mut stale_local: Vec<(String, std::path::PathBuf, String, String)> = Vec::new();
    {
        let mcp = inner.mcp.lock().unwrap();
        for f in local_fleets.iter_mut() {
            let Some(b) = f.brain.as_mut() else {
                continue;
            };
            match mcp.get(&f.name) {
                Some(entry) => {
                    b.mcp_connected = entry.connected;
                    if !entry.in_flight && entry.checked_at.elapsed() >= SLOW_EVERY {
                        if let Some(meta) = local_map.get(&f.name) {
                            stale_local.push((
                                f.name.clone(),
                                meta.home_dir.clone(),
                                b.name.clone(),
                                b.url.clone(),
                            ));
                        }
                    }
                }
                None => {
                    if let Some(meta) = local_map.get(&f.name) {
                        stale_local.push((
                            f.name.clone(),
                            meta.home_dir.clone(),
                            b.name.clone(),
                            b.url.clone(),
                        ));
                    }
                }
            }
        }
    }

    {
        let mut st = inner.state.lock().unwrap();
        st.fleets = local_fleets.clone();
        st.updated_at_ms = now_ms();
        st.last_error = None;
        st.refreshing = false;
    }

    if let Some(engine) = inner.alerts.lock().unwrap().clone() {
        engine.observe(&local_fleets[..]);
    }
    if let Some(c) = inner.collector.lock().unwrap().clone() {
        c.snapshot(&local_fleets[..]);
    }

    for (name, home_dir, brain_name, brain_url) in stale_local {
        {
            let mut mcp = inner.mcp.lock().unwrap();
            let entry = mcp.entry(name.clone()).or_insert(McpCache {
                connected: None,
                checked_at: Instant::now(),
                in_flight: true,
            });
            entry.in_flight = true;
        }
        let inner = Arc::clone(inner);
        std::thread::spawn(move || {
            let res = local::check_mcp_connected(&home_dir, &brain_name, &brain_url);
            finish_mcp_probe(&inner, &name, res);
        });
    }
}

fn finish_mcp_probe(inner: &Inner, name: &str, result: Option<bool>) {
    let now = Instant::now();
    match result {
        Some(ok) => {
            inner.mcp.lock().unwrap().insert(
                name.to_string(),
                McpCache {
                    connected: Some(ok),
                    checked_at: now,
                    in_flight: false,
                },
            );
            let mut st = inner.state.lock().unwrap();
            if let Some(b) = st
                .fleets
                .iter_mut()
                .find(|f| f.name == name)
                .and_then(|f| f.brain.as_mut())
            {
                b.mcp_connected = Some(ok);
            }
        }
        None => {
            let retry_stamp = now
                .checked_sub(SLOW_EVERY.saturating_sub(MCP_RETRY_EVERY))
                .unwrap_or(now);
            let mut mcp = inner.mcp.lock().unwrap();
            let entry = mcp.entry(name.to_string()).or_insert(McpCache {
                connected: None,
                checked_at: retry_stamp,
                in_flight: false,
            });
            entry.in_flight = false;
            entry.checked_at = retry_stamp;
        }
    }
}

fn warp_tab_config_command(name: &str, agent: &str, command: &str) -> (String, String) {
    let stem = format!("lattice_{}_{}", name.replace('-', "_"), agent.replace('-', "_"));
    let body = format!(
        "# Generated by Lattice. Safe to delete; regenerated on use.\n\
         name = \"Lattice · {name} · {agent}\"\n\n\
         [[panes]]\n\
         id = \"main\"\n\
         type = \"terminal\"\n\
         is_focused = true\n\
         directory = \"~\"\n\
         commands = ['{command}', 'exit']\n"
    );
    (stem, body)
}

fn herd_label(name: &str, title: &str) -> String {
    let t = title.trim();
    let ok = !t.is_empty()
        && t.len() <= 40
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !t.starts_with('-');
    if ok {
        t.to_string()
    } else {
        name.to_string()
    }
}

fn herd_color(fleet: &str) -> &'static str {
    const COLORS: [&str; 6] = ["green", "blue", "magenta", "cyan", "yellow", "red"];
    let h = fleet
        .bytes()
        .fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize));
    COLORS[h % COLORS.len()]
}

type HerdTab = (String, String, Vec<(String, String)>);

fn herd_tab_config_local(
    herdr_bin: &str,
    fleet: &str,
    session: &str,
    agents: &[(String, String)],
    script_dir: &str,
) -> Result<HerdTab, AppError> {
    let stem = format!("lattice_herd_{}", fleet.replace('-', "_"));
    let title = format!("{} HERD", fleet.to_uppercase());
    let mut scripts = Vec::new();
    let mut leaves = Vec::new();
    let mut used = std::collections::HashSet::new();
    for (i, (name, t)) in agents.iter().enumerate() {
        let mut label = herd_label(name, t);
        if !used.insert(label.clone()) {
            label = format!("{label}-{i}");
            used.insert(label.clone());
        }
        let cmd = local::local_attach_line(session, name, herdr_bin)?;
        scripts.push((
            label.clone(),
            format!(
                "#!/bin/sh\n# Generated by Lattice: attach to {fleet}/{name}. Detach with ctrl+b then q.\nexec env {cmd}\n"
            ),
        ));
        leaves.push((format!("a{i}"), label));
    }
    let mut body = format!(
        "# Generated by Lattice. Safe to delete; regenerated on use.\n\
         name = \"Lattice · {title}\"\n\
         title = \"{title}\"\n\
         color = \"{}\"\n",
        herd_color(fleet)
    );
    let leaf = |id: &str, label: &str, focus: bool| {
        format!(
            "\n[[panes]]\nid = \"{id}\"\ntype = \"terminal\"\ndirectory = \"{script_dir}\"\ncommands = [\"./{label}\", \"exit\"]\n{}",
            if focus { "is_focused = true\n" } else { "" }
        )
    };
    if leaves.len() == 1 {
        body += &leaf(&leaves[0].0, &leaves[0].1, true);
        return Ok((stem, body, scripts));
    }
    let rows: Vec<&[(String, String)]> = leaves.chunks(3).collect();
    let row_ids: Vec<String> = rows
        .iter()
        .enumerate()
        .map(|(r, row)| {
            if row.len() == 1 {
                row[0].0.clone()
            } else {
                format!("row{r}")
            }
        })
        .collect();
    if rows.len() == 1 {
        let ids: Vec<String> = leaves.iter().map(|(id, _)| format!("\"{id}\"")).collect();
        body += &format!(
            "\n[[panes]]\nid = \"root\"\nsplit = \"horizontal\"\nchildren = [{}]\n",
            ids.join(", ")
        );
    } else {
        let ids: Vec<String> = row_ids.iter().map(|id| format!("\"{id}\"")).collect();
        body += &format!(
            "\n[[panes]]\nid = \"root\"\nsplit = \"vertical\"\nchildren = [{}]\n",
            ids.join(", ")
        );
        for (r, row) in rows.iter().enumerate() {
            if row.len() > 1 {
                let ids: Vec<String> = row.iter().map(|(id, _)| format!("\"{id}\"")).collect();
                body += &format!(
                    "\n[[panes]]\nid = \"row{r}\"\nsplit = \"horizontal\"\nchildren = [{}]\n",
                    ids.join(", ")
                );
            }
        }
    }
    for (i, (id, label)) in leaves.iter().enumerate() {
        body += &leaf(id, label, i == 0);
    }
    Ok((stem, body, scripts))
}

async fn run_blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, AppError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| AppError::Io(std::io::Error::other(e.to_string())))
}

fn home_and_repo(
    kv: &crate::kv::KvStore,
) -> Result<(std::path::PathBuf, std::path::PathBuf, Option<String>), AppError> {
    let home = std::env::var("HOME")
        .map(std::path::PathBuf::from)
        .map_err(|_| AppError::Invalid("HOME"))?;
    let override_dir = kv.get_internal(provision::KV_REPO_DIR_KEY);
    let saved_url = kv.get_internal(provision::KV_REPO_URL_KEY);
    let repo_dir = provision::resolve_repo_dir(&home, override_dir.as_deref());
    let repo_url = provision::resolve_repo_url(saved_url.as_deref());
    Ok((home, repo_dir, repo_url))
}

// ---- Tauri commands ----

#[tauri::command]
pub fn fleet_cached(bridge: State<'_, FleetBridge>) -> FleetState {
    bridge.ensure_started();
    bridge.0.state.lock().unwrap().clone()
}

#[tauri::command]
pub fn fleet_refresh_now(bridge: State<'_, FleetBridge>) {
    bridge.0.manual.store(true, Ordering::Relaxed);
    bridge.nudge();
}

#[tauri::command]
pub async fn herd_agent_view(
    name: String,
    agent: String,
    lines: u32,
    bridge: State<'_, FleetBridge>,
) -> Result<String, AppError> {
    if !valid_name(&name) || !valid_name(&agent) {
        return Err(AppError::Invalid("fleet/agent name"));
    }
    let meta = bridge
        .local_meta_of(&name)
        .ok_or(AppError::Invalid("unknown local fleet"))?;
    let lines = lines.clamp(LINES_MIN, LINES_MAX);
    let _busy = crate::dock_icon::busy();
    run_blocking(move || local::read_agent(&meta.session, &agent, lines)).await?
}

#[tauri::command]
pub async fn herd_agent_explain(
    name: String,
    agent: String,
    bridge: State<'_, FleetBridge>,
) -> Result<String, AppError> {
    if !valid_name(&name) || !valid_name(&agent) {
        return Err(AppError::Invalid("fleet/agent name"));
    }
    let meta = bridge
        .local_meta_of(&name)
        .ok_or(AppError::Invalid("unknown local fleet"))?;
    let _busy = crate::dock_icon::busy();
    run_blocking(move || local::explain_agent(&meta.session, &agent)).await?
}

#[tauri::command]
pub fn herd_terminal_open(
    app: tauri::AppHandle,
    name: String,
    agent: String,
    cols: u16,
    rows: u16,
    bridge: State<'_, FleetBridge>,
    terms: State<'_, terminal::TerminalManager>,
) -> Result<String, AppError> {
    if !valid_name(&name) || !valid_name(&agent) {
        return Err(AppError::Invalid("fleet/agent name"));
    }
    let meta = bridge
        .local_meta_of(&name)
        .ok_or(AppError::Invalid("unknown local fleet"))?;
    let herdr_bin = local::resolve_herdr_path()?;
    terms.open_agent(app, &meta.session, &agent, &herdr_bin, cols, rows)
}

#[tauri::command]
pub fn herd_terminal_write(
    id: String,
    data: String,
    terms: State<'_, terminal::TerminalManager>,
) -> Result<(), AppError> {
    terms.write(&id, &data)
}

#[tauri::command]
pub fn herd_terminal_resize(
    id: String,
    cols: u16,
    rows: u16,
    terms: State<'_, terminal::TerminalManager>,
) -> Result<(), AppError> {
    terms.resize(&id, cols, rows)
}

#[tauri::command]
pub fn herd_terminal_close(
    id: String,
    terms: State<'_, terminal::TerminalManager>,
) -> Result<(), AppError> {
    terms.close(&id)
}

#[tauri::command]
pub fn herd_open_in_warp(
    name: String,
    agent: String,
    bridge: State<'_, FleetBridge>,
) -> Result<(), AppError> {
    let _busy = crate::dock_icon::busy();
    if !valid_name(&name) || !valid_name(&agent) {
        return Err(AppError::Invalid("fleet/agent name"));
    }
    let meta = bridge
        .local_meta_of(&name)
        .ok_or(AppError::Invalid("unknown local fleet"))?;
    let herdr_bin = local::resolve_herdr_path()?;
    let cmd = local::local_attach_line(&meta.session, &agent, &herdr_bin)?;
    let (stem, body) = warp_tab_config_command(&name, &agent, &cmd);
    if !std::path::Path::new("/Applications/Warp.app").exists() {
        return Err(AppError::Io(std::io::Error::other(
            "Warp is not installed (/Applications/Warp.app)",
        )));
    }
    let home = std::env::var("HOME").map_err(|_| AppError::Invalid("HOME"))?;
    let dir = std::path::Path::new(&home).join(".warp").join("tab_configs");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(format!("{stem}.toml")), body)?;
    open::that_detached(format!("warp://tab_config/{stem}")).map_err(AppError::Io)
}

#[tauri::command]
pub fn fleet_open_in_warp(name: String, bridge: State<'_, FleetBridge>) -> Result<usize, AppError> {
    let _busy = crate::dock_icon::busy();
    if !valid_name(&name) {
        return Err(AppError::Invalid("fleet name"));
    }
    let meta = bridge
        .local_meta_of(&name)
        .ok_or(AppError::Invalid("unknown local fleet"))?;
    let agents: Vec<(String, String)> = {
        let st = bridge.0.state.lock().unwrap();
        let f = st
            .fleets
            .iter()
            .find(|f| f.name == name)
            .ok_or(AppError::Invalid("unknown fleet"))?;
        f.agents
            .iter()
            .filter(|a| valid_name(&a.name))
            .map(|a| (a.name.clone(), a.title.clone()))
            .collect()
    };
    if agents.is_empty() {
        return Err(AppError::Invalid("this fleet has no running agents"));
    }
    if !std::path::Path::new("/Applications/Warp.app").exists() {
        return Err(AppError::Io(std::io::Error::other(
            "Warp is not installed (/Applications/Warp.app)",
        )));
    }
    let home = std::env::var("HOME").map_err(|_| AppError::Invalid("HOME"))?;
    let script_dir = std::path::Path::new(&home)
        .join(".lattice")
        .join("herd")
        .join(&name);
    std::fs::create_dir_all(&script_dir)?;
    let script_dir_s = script_dir.to_string_lossy().into_owned();
    if script_dir_s
        .chars()
        .any(|c| c == '"' || c == '\\' || c.is_control())
    {
        return Err(AppError::Invalid("home directory path"));
    }
    let herdr_bin = local::resolve_herdr_path()?;
    let (stem, body, scripts) =
        herd_tab_config_local(&herdr_bin, &name, &meta.session, &agents, &script_dir_s)?;
    for (file, contents) in &scripts {
        let p = script_dir.join(file);
        std::fs::write(&p, contents)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755))?;
        }
    }
    let tab_dir = std::path::Path::new(&home).join(".warp").join("tab_configs");
    std::fs::create_dir_all(&tab_dir)?;
    std::fs::write(tab_dir.join(format!("{stem}.toml")), body)?;
    open::that_detached(format!("warp://tab_config/{stem}")).map_err(AppError::Io)?;
    Ok(agents.len())
}

#[tauri::command]
pub async fn local_herd_config_get(
    kv: State<'_, crate::kv::KvStore>,
) -> Result<provision::LocalHerdConfigInfo, AppError> {
    let (home, repo_dir, repo_url) = home_and_repo(&kv)?;
    run_blocking(move || provision::inspect_config_in(&home, &repo_dir, repo_url.as_deref())).await
}

#[tauri::command]
pub async fn local_herd_config_set(
    input: provision::SetLocalHerdConfigInput,
    kv: State<'_, crate::kv::KvStore>,
) -> Result<provision::LocalHerdConfigInfo, AppError> {
    let home = std::env::var("HOME")
        .map(std::path::PathBuf::from)
        .map_err(|_| AppError::Invalid("HOME"))?;
    if let Some(url) = input.repo_url.as_deref() {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            kv.set_internal(provision::KV_REPO_URL_KEY, "")?;
        } else {
            let valid = provision::validate_repo_url(trimmed)?;
            kv.set_internal(provision::KV_REPO_URL_KEY, &valid)?;
        }
    }
    if let Some(dir) = input.repo_dir.as_deref() {
        let trimmed = dir.trim();
        if trimmed.is_empty() {
            kv.set_internal(provision::KV_REPO_DIR_KEY, "")?;
        } else {
            let valid = provision::validate_repo_dir_override(&home, trimmed)?;
            kv.set_internal(provision::KV_REPO_DIR_KEY, &valid.to_string_lossy())?;
        }
    }
    let (home, repo_dir, repo_url) = home_and_repo(&kv)?;
    run_blocking(move || provision::inspect_config_in(&home, &repo_dir, repo_url.as_deref())).await
}

#[tauri::command]
pub async fn local_herd_config_sync(
    bridge: State<'_, FleetBridge>,
    kv: State<'_, crate::kv::KvStore>,
) -> Result<provision::SyncRepoResult, AppError> {
    let _busy = crate::dock_icon::busy();
    let (home, repo_dir, repo_url) = home_and_repo(&kv)?;
    let inner = Arc::clone(&bridge.0);
    run_blocking(move || {
        let _guard = inner.provision_lock.lock().unwrap_or_else(|p| p.into_inner());
        let (action, note) =
            provision::sync_repo_in(&home, &repo_dir, repo_url.as_deref(), true)?;
        let config = provision::inspect_config_in(&home, &repo_dir, repo_url.as_deref());
        Ok(provision::SyncRepoResult {
            config,
            action,
            note,
        })
    })
    .await?
}

#[tauri::command]
pub async fn local_herd_create(
    input: provision::CreateLocalHerdInput,
    bridge: State<'_, FleetBridge>,
    kv: State<'_, crate::kv::KvStore>,
    secrets: State<'_, crate::state::SecretsState>,
) -> Result<provision::CreateLocalHerdResult, AppError> {
    let _busy = crate::dock_icon::busy();
    let (home, repo_dir, repo_url) = home_and_repo(&kv)?;
    let inner = Arc::clone(&bridge.0);
    let registry = secrets.registry.clone();
    let res = run_blocking(move || {
        let _guard = inner.provision_lock.lock().unwrap_or_else(|p| p.into_inner());
        provision::create_herd_in(&home, &repo_dir, repo_url.as_deref(), input, |s| {
            redact::scrub(s, &registry)
        })
    })
    .await??;
    bridge.0.manual.store(true, Ordering::Relaxed);
    bridge.nudge();
    Ok(res)
}

#[tauri::command]
pub async fn local_herd_action(
    name: String,
    action: String,
    bridge: State<'_, FleetBridge>,
    kv: State<'_, crate::kv::KvStore>,
    secrets: State<'_, crate::state::SecretsState>,
) -> Result<provision::LocalHerdActionResult, AppError> {
    if !valid_name(&name) {
        return Err(AppError::Invalid("fleet name"));
    }
    let act = provision::LocalHerdAction::parse(&action)
        .ok_or(AppError::Invalid("local herd action"))?;
    let meta = bridge
        .local_meta_of(&name)
        .ok_or(AppError::Invalid("unknown local fleet"))?;
    if !meta.managed {
        return Err(AppError::Invalid("herd is not managed via fleet tools"));
    }
    let _busy = crate::dock_icon::busy();
    let (home, repo_dir, _) = home_and_repo(&kv)?;
    let inner = Arc::clone(&bridge.0);
    let registry = secrets.registry.clone();
    let slug = meta.slug;
    let res = run_blocking(move || {
        let _guard = inner.provision_lock.lock().unwrap_or_else(|p| p.into_inner());
        provision::run_herd_action_in(&home, &repo_dir, &slug, act, |s| {
            redact::scrub(s, &registry)
        })
    })
    .await??;
    bridge.0.manual.store(true, Ordering::Relaxed);
    bridge.nudge();
    Ok(res)
}

#[tauri::command]
pub async fn local_herd_inbox_read(
    inbox_id: Option<String>,
    secrets: State<'_, crate::state::SecretsState>,
) -> Result<inbox::LocalHerdInboxSnapshot, AppError> {
    let _busy = crate::dock_icon::busy();
    let home = std::env::var("HOME")
        .map(std::path::PathBuf::from)
        .map_err(|_| AppError::Invalid("HOME"))?;
    let registry = secrets.registry.clone();
    run_blocking(move || {
        inbox::read_inbox_in(&home, inbox_id.as_deref(), |s| redact::scrub(s, &registry))
    })
    .await?
}

#[tauri::command]
pub async fn local_herd_inbox_set(
    input: provision::SetLocalHerdInboxInput,
    bridge: State<'_, FleetBridge>,
) -> Result<provision::SetLocalHerdInboxResult, AppError> {
    if !valid_name(&input.fleet) {
        return Err(AppError::Invalid("fleet name"));
    }
    let meta = bridge
        .local_meta_of(&input.fleet)
        .ok_or(AppError::Invalid("unknown local fleet"))?;
    let _busy = crate::dock_icon::busy();
    let home = std::env::var("HOME")
        .map(std::path::PathBuf::from)
        .map_err(|_| AppError::Invalid("HOME"))?;
    let inner = Arc::clone(&bridge.0);
    let slug = meta.slug;
    let home_dir = meta.home_dir;
    let res = run_blocking(move || {
        let _guard = inner.provision_lock.lock().unwrap_or_else(|p| p.into_inner());
        provision::set_herd_inbox_in(
            &home,
            &input.fleet,
            &slug,
            &home_dir,
            &input.inbox_id,
            input.mode.as_deref(),
        )
    })
    .await??;
    bridge.0.manual.store(true, Ordering::Relaxed);
    bridge.nudge();
    Ok(res)
}

#[tauri::command]
pub async fn local_herd_brain_set(
    input: provision::SetLocalHerdBrainInput,
    bridge: State<'_, FleetBridge>,
) -> Result<provision::SetLocalHerdBrainResult, AppError> {
    if !valid_name(&input.fleet) {
        return Err(AppError::Invalid("fleet name"));
    }
    let meta = bridge
        .local_meta_of(&input.fleet)
        .ok_or(AppError::Invalid("unknown local fleet"))?;
    let _busy = crate::dock_icon::busy();
    let home = std::env::var("HOME")
        .map(std::path::PathBuf::from)
        .map_err(|_| AppError::Invalid("HOME"))?;
    let inner = Arc::clone(&bridge.0);
    let fleet_name = input.fleet.clone();
    let slug = meta.slug;
    let home_dir = meta.home_dir;
    let res = run_blocking(move || {
        let _guard = inner.provision_lock.lock().unwrap_or_else(|p| p.into_inner());
        provision::set_herd_brain_in(
            &home,
            &input.fleet,
            &slug,
            &home_dir,
            &input.brain_name,
            &input.brain_url,
            input.required,
        )
    })
    .await??;
    bridge.0.mcp.lock().unwrap().remove(&fleet_name);
    bridge.0.manual.store(true, Ordering::Relaxed);
    bridge.nudge();
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_validation() {
        assert!(valid_name("personal"));
        assert!(valid_name("junior-dev-1"));
        assert!(!valid_name("Personal"));
        assert!(!valid_name("a b"));
        assert!(!valid_name("a;b"));
        assert!(!valid_name("$(x)"));
        assert!(!valid_name(""));
    }

    #[test]
    fn herd_labels_are_safe_file_names() {
        assert_eq!(herd_label("lead-dev", "Lead-Dev"), "Lead-Dev");
        assert_eq!(herd_label("lead-dev", "✳ Lead Dev"), "lead-dev");
        assert_eq!(herd_label("x", "../evil"), "x");
        assert_eq!(herd_label("x", "-rf"), "x");
        assert_eq!(herd_label("x", ""), "x");
        let dup = vec![
            ("a".to_string(), "Dev".to_string()),
            ("b".to_string(), "Dev".to_string()),
        ];
        let (_, _, scripts) =
            herd_tab_config_local("/opt/homebrew/bin/herdr", "team", "Herd-team", &dup, "/d")
                .unwrap();
        assert_eq!(scripts[0].0, "Dev");
        assert_eq!(scripts[1].0, "Dev-1");
    }

    #[test]
    fn local_warp_tabs_attach_directly_without_ssh() {
        let cmd =
            local::local_attach_line("Herd-team", "lead-dev", "/opt/homebrew/bin/herdr").unwrap();
        let (stem, body) = warp_tab_config_command("team", "lead-dev", &cmd);
        assert_eq!(stem, "lattice_team_lead_dev");
        assert!(body.contains(
            "commands = ['HERDR_SESSION=Herd-team /opt/homebrew/bin/herdr agent attach lead-dev', 'exit']"
        ));
        assert!(!body.contains("ssh"));
    }

    #[test]
    fn mcp_probe_in_flight_and_timeout_never_fabricate_false() {
        let bridge = FleetBridge::default();
        bridge.0.state.lock().unwrap().fleets.push(FleetSnapshot {
            name: "main".into(),
            session: "Herd-main".into(),
            service_active: true,
            local: true,
            local_managed: true,
            inbox: None,
            brain: Some(FleetBrain {
                name: "local-brain".into(),
                url: "http://127.0.0.1:8080/mcp".into(),
                required: false,
                reachable: true,
                mcp_connected: None,
            }),
            agents: Vec::new(),
            error: None,
        });
        bridge.0.mcp.lock().unwrap().insert(
            "main".into(),
            McpCache {
                connected: None,
                checked_at: Instant::now(),
                in_flight: true,
            },
        );
        finish_mcp_probe(&bridge.0, "main", None);
        let entry = bridge.0.mcp.lock().unwrap()["main"];
        assert!(!entry.in_flight);
        assert_eq!(entry.connected, None);

        finish_mcp_probe(&bridge.0, "main", Some(true));
        let entry = bridge.0.mcp.lock().unwrap()["main"];
        assert!(!entry.in_flight);
        assert_eq!(entry.connected, Some(true));
    }
}
