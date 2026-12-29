//! Local herd discovery and execution (`$HOME/herd-*`).
//!
//! A Mac operator can run one or more local Herdr herds under `$HOME/herd-<slug>` (for example
//! `~/herd-main`). Each local herd may point at either a remote brain (`https://...`) or a
//! locally running brain (`http://localhost:<port>/mcp`, `http://127.0.0.1:<port>/mcp`).
//!
//! Security boundaries:
//! - Never executes `.env` files in a shell; parses only an explicit allowlist of non-secret keys.
//! - Never reads `*.token` files, `~/.claude.json`, or `headers`/`env` fields from `.mcp.json`.
//! - Never shells out (`sh -c`); runs resolved binaries directly with validated argv slices.
//! - Probes brain URLs through `brain_client::netpolicy` (blocks metadata, link-local, userinfo,
//!   redirects, and non-HTTP schemes; allows HTTPS and loopback HTTP).

use super::{parse_agents_block, valid_name, FleetBrain, FleetInbox, FleetSnapshot};
use crate::error::AppError;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const HERDR_TIMEOUT: Duration = Duration::from_secs(6);
const CLAUDE_MCP_TIMEOUT: Duration = Duration::from_secs(15);
const BRAIN_PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const BRAIN_PROBE_BODY: &str = r#"{"jsonrpc":"2.0","id":"herd-probe","method":"ping","params":{}}"#;

/// Non-secret metadata for a discovered local herd under `$HOME/herd-<slug>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LocalBrainConfig {
    pub name: String,
    pub url: String,
    pub required: bool,
}

/// Non-secret metadata for a herd's resolved inbox (`shared`, `herd`, or `named`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LocalInboxConfig {
    pub id: String,
    pub root: PathBuf,
    /// `shared` | `herd` | `named`
    pub scope: String,
}

/// Discovered local herd definition, kept in Rust memory (never trusting webview paths/sessions).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LocalHerdMeta {
    pub slug: String,
    pub home_dir: PathBuf,
    pub session: String,
    pub brain: Option<LocalBrainConfig>,
    pub inbox: LocalInboxConfig,
    /// True when `~/.config/herd/herds/<slug>.env` exists (managed via local fleet tools).
    pub managed: bool,
}

/// Valid inbox identifier: `[a-z0-9][a-z0-9-]{0,47}`.
pub(super) fn valid_inbox_id(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 48
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// Default shared inbox directory (`~/.local/share/herd/inbox`).
pub(super) fn shared_inbox_root(home: &Path) -> PathBuf {
    home.join(".local").join("share").join("herd").join("inbox")
}

/// Directory containing named multi-herd inboxes (`~/.local/share/herd/inboxes`).
pub(super) fn named_inboxes_dir(home: &Path) -> PathBuf {
    home.join(".local").join("share").join("herd").join("inboxes")
}

/// Expand `~` / `$HOME` and accept only paths strictly under `home` without `..` segments.
pub(super) fn safe_under_home(home: &Path, raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    let expanded = expand_home_path(trimmed, home);
    if expanded.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let abs = if expanded.is_absolute() {
        expanded
    } else {
        home.join(expanded)
    };
    (abs.starts_with(home) && abs != home).then_some(abs)
}

fn sanitize_inbox_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in raw.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if valid_inbox_id(&out) {
        out
    } else {
        "custom".to_string()
    }
}

/// Classify a resolved inbox root path into `(id, root, scope)`.
pub(super) fn classify_inbox_root(
    home: &Path,
    root: &Path,
    explicit_id: Option<&str>,
) -> LocalInboxConfig {
    let shared = shared_inbox_root(home);
    if same_dir(root, &shared) {
        return LocalInboxConfig {
            id: "shared".to_string(),
            root: shared,
            scope: "shared".to_string(),
        };
    }

    let named_dir = named_inboxes_dir(home);
    if let (Some(parent), Some(name)) = (root.parent(), root.file_name().and_then(|n| n.to_str())) {
        if same_dir(parent, &named_dir) && valid_inbox_id(name) {
            return LocalInboxConfig {
                id: name.to_string(),
                root: root.to_path_buf(),
                scope: "named".to_string(),
            };
        }
    }

    // Check `<home>/herd-<slug>/state/inbox` or `<home>/herd-<slug>/inbox`.
    if root.file_name().and_then(|n| n.to_str()) == Some("inbox") {
        if let Some(p1) = root.parent() {
            let herd_dir = if p1.file_name().and_then(|n| n.to_str()) == Some("state") {
                p1.parent()
            } else {
                Some(p1)
            };
            if let Some(hd) = herd_dir {
                if let (Some(hp), Some(hname)) = (hd.parent(), hd.file_name().and_then(|n| n.to_str())) {
                    if same_dir(hp, home) {
                        if let Some(slug) = hname.strip_prefix("herd-") {
                            if valid_inbox_id(slug) {
                                return LocalInboxConfig {
                                    id: slug.to_string(),
                                    root: root.to_path_buf(),
                                    scope: "herd".to_string(),
                                };
                            }
                        }
                    }
                }
            }
        }
    }

    let id = explicit_id
        .map(str::trim)
        .filter(|s| valid_inbox_id(s))
        .map(str::to_string)
        .unwrap_or_else(|| {
            root.file_name()
                .and_then(|n| n.to_str())
                .map(sanitize_inbox_slug)
                .unwrap_or_else(|| "custom".to_string())
        });
    LocalInboxConfig {
        id,
        root: root.to_path_buf(),
        scope: "named".to_string(),
    }
}

/// Herdr session name: `[A-Za-z0-9_.-]`, non-empty, <= 128 chars, never starts with `-`.
pub(super) fn valid_session(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// A resolved binary path safe to embed in generated Warp commands/scripts.
pub(super) fn safe_bin_path(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('-')
        && p.chars()
            .all(|c| !c.is_control() && !c.is_whitespace() && !matches!(c, '\'' | '"' | '\\' | '$' | '`' | ';'))
}

/// Resolve an installed CLI binary (`herdr`, `claude`) even when launched from a macOS `.app`
/// bundle whose `PATH` omits Homebrew and user-local directories.
pub(super) fn resolve_binary(name: &str, home: Option<&Path>) -> Option<PathBuf> {
    if !valid_name(name) {
        return None;
    }
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for extra in ["/opt/homebrew/bin", "/usr/local/bin"] {
        let p = PathBuf::from(extra);
        if !dirs.contains(&p) {
            dirs.push(p);
        }
    }
    if let Some(h) = home {
        for rel in [".local/bin", ".cargo/bin", ".bun/bin"] {
            let p = h.join(rel);
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }
    dirs.into_iter().map(|d| d.join(name)).find(|p| is_executable(p))
}

fn is_executable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Parse only allowlisted non-secret keys from a herd `.env` definition file.
#[derive(Debug, Default, Clone)]
struct HerdEnvDef {
    session: Option<String>,
    home: Option<String>,
    brain_name: Option<String>,
    brain_url: Option<String>,
    brain_required: Option<bool>,
    inbox_id: Option<String>,
    inbox_root: Option<String>,
}

pub(super) fn unquote_env_value(raw: &str) -> String {
    let s = raw.trim();
    if let Some(rest) = s.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return rest[..end].to_string();
        }
    } else if let Some(rest) = s.strip_prefix('\'') {
        if let Some(end) = rest.find('\'') {
            return rest[..end].to_string();
        }
    }
    // Strip unquoted trailing comment ("val # note") only when preceded by whitespace.
    let mut out = s;
    if let Some(idx) = s.find(" #") {
        out = s[..idx].trim_end();
    }
    out.to_string()
}

fn parse_env_bool(v: &str) -> bool {
    v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes")
}

fn parse_herd_env(text: &str) -> HerdEnvDef {
    let mut def = HerdEnvDef::default();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map(str::trim_start).unwrap_or(line);
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = unquote_env_value(val);
        match key {
            "HERD_SESSION" if valid_session(&val) => def.session = Some(val),
            "HERD_HOME" if !val.is_empty() => def.home = Some(val),
            "BRAIN_NAME" if !val.is_empty() => def.brain_name = Some(val),
            "BRAIN_URL" if is_http_url(&val) => def.brain_url = Some(val),
            "BRAIN_REQUIRED" => def.brain_required = Some(parse_env_bool(&val)),
            "HERD_INBOX_ID" if valid_inbox_id(&val) => def.inbox_id = Some(val),
            "HERD_INBOX_ROOT" if !val.is_empty() && !val.chars().any(char::is_control) => {
                def.inbox_root = Some(val);
            }
            _ => {}
        }
    }
    def
}

fn is_http_url(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && !s.chars().any(char::is_control)
        && !s.chars().any(char::is_whitespace)
}

fn expand_home_path(raw: &str, home: &Path) -> PathBuf {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed == "~" || trimmed == "$HOME" {
        return home.to_path_buf();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home.join(rest);
    }
    if let Some(rest) = trimmed.strip_prefix("$HOME/") {
        return home.join(rest);
    }
    if let Some(rest) = trimmed.strip_prefix("${HOME}/") {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

pub(super) fn same_dir(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// Collect all non-secret `.env` herd definition files under `$HOME/.config/herd*`.
fn load_config_env_defs(home: &Path) -> Vec<HerdEnvDef> {
    let mut defs = Vec::new();
    let cfg = home.join(".config");
    let Ok(entries) = std::fs::read_dir(&cfg) else {
        return defs;
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            // Skip herdr itself; match `herd` and `herd-*` (e.g. `herd-team`, `herd-personal`).
            let is_herd_cfg = name == "herd" || name.starts_with("herd-");
            (is_herd_cfg && e.path().is_dir()).then(|| e.path())
        })
        .collect();
    dirs.sort();
    for dir in dirs {
        for sub in [dir.join("herds"), dir] {
            let Ok(files) = std::fs::read_dir(&sub) else {
                continue;
            };
            let mut env_files: Vec<PathBuf> = files
                .flatten()
                .filter_map(|e| {
                    let p = e.path();
                    let name = e.file_name();
                    let name = name.to_string_lossy().to_ascii_lowercase();
                    let ok = p.is_file()
                        && name.ends_with(".env")
                        && !name.contains("token")
                        && !name.contains("secret");
                    ok.then_some(p)
                })
                .collect();
            env_files.sort();
            for p in env_files {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    defs.push(parse_herd_env(&text));
                }
            }
        }
    }
    defs
}

/// Parse an `.mcp.json` file for a brain MCP server entry. Only `name` (map key) and `url` are
/// read; `headers`, `env`, and all other fields are ignored.
fn parse_mcp_json_brain(text: &str) -> Option<LocalBrainConfig> {
    let root: serde_json::Value = serde_json::from_str(text).ok()?;
    let servers = root.get("mcpServers")?.as_object()?;
    let mut brain_named: Vec<(String, String)> = Vec::new();
    let mut mcp_path_fallback: Vec<(String, String)> = Vec::new();
    for (name, cfg) in servers {
        let Some(url) = cfg.get("url").and_then(|u| u.as_str()).map(str::trim) else {
            continue;
        };
        if !is_http_url(url) {
            continue;
        }
        if name.to_ascii_lowercase().contains("brain") {
            brain_named.push((name.clone(), url.to_string()));
        } else {
            let path_part = url.split('?').next().unwrap_or(url).trim_end_matches('/');
            if path_part.ends_with("/mcp") {
                mcp_path_fallback.push((name.clone(), url.to_string()));
            }
        }
    }
    brain_named.sort_by(|a, b| a.0.cmp(&b.0));
    if let Some((name, url)) = brain_named.into_iter().next() {
        return Some(LocalBrainConfig { name, url, required: false });
    }
    // Only use non-"brain"-named fallback when unambiguous (exactly one HTTP `/mcp` server).
    if mcp_path_fallback.len() == 1 {
        let (name, url) = mcp_path_fallback.remove(0);
        return Some(LocalBrainConfig { name, url, required: false });
    }
    None
}

/// Read existing Herdr session directory names under `$HOME/.config/herdr/sessions/`.
fn list_herdr_sessions(home: &Path) -> Vec<String> {
    let dir = home.join(".config").join("herdr").join("sessions");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (e.path().is_dir() && valid_session(&name)).then_some(name)
        })
        .collect();
    out.sort();
    out
}

fn match_session_from_list(slug: &str, sessions: &[String]) -> Option<String> {
    let want_herd = format!("Herd-{slug}");
    if let Some(s) = sessions.iter().find(|s| *s == &want_herd) {
        return Some(s.clone());
    }
    let want_lower = format!("herd-{slug}");
    if let Some(s) = sessions
        .iter()
        .find(|s| s.eq_ignore_ascii_case(&want_lower) || s.eq_ignore_ascii_case(slug))
    {
        return Some(s.clone());
    }
    None
}

fn merge_env(base: Option<&HerdEnvDef>, local: Option<&HerdEnvDef>) -> HerdEnvDef {
    HerdEnvDef {
        session: local.and_then(|d| d.session.clone()).or_else(|| base.and_then(|d| d.session.clone())),
        home: local.and_then(|d| d.home.clone()).or_else(|| base.and_then(|d| d.home.clone())),
        brain_name: local.and_then(|d| d.brain_name.clone()).or_else(|| base.and_then(|d| d.brain_name.clone())),
        brain_url: local.and_then(|d| d.brain_url.clone()).or_else(|| base.and_then(|d| d.brain_url.clone())),
        brain_required: local.and_then(|d| d.brain_required).or_else(|| base.and_then(|d| d.brain_required)),
        inbox_id: local.and_then(|d| d.inbox_id.clone()).or_else(|| base.and_then(|d| d.inbox_id.clone())),
        inbox_root: local.and_then(|d| d.inbox_root.clone()).or_else(|| base.and_then(|d| d.inbox_root.clone())),
    }
}

/// Discover all local herds configured under `home/herd-*`.
pub(super) fn discover_in(home: &Path) -> Vec<LocalHerdMeta> {
    let Ok(entries) = std::fs::read_dir(home) else {
        return Vec::new();
    };
    let mut herd_dirs: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if !path.is_dir() {
                return None;
            }
            let file_name = e.file_name();
            let file_name = file_name.to_str()?;
            let slug = file_name.strip_prefix("herd-")?;
            valid_name(slug).then(|| (slug.to_string(), path))
        })
        .collect();
    herd_dirs.sort_by(|a, b| a.0.cmp(&b.0));

    if herd_dirs.is_empty() {
        return Vec::new();
    }

    let config_defs = load_config_env_defs(home);
    let herdr_sessions = list_herdr_sessions(home);

    herd_dirs
        .into_iter()
        .map(|(slug, home_dir)| {
            // 1. Match an `.env` definition from `~/.config/herd*/...` by HERD_HOME, then by session name.
            let expected_session = format!("Herd-{slug}");
            let cfg_def = config_defs
                .iter()
                .find(|d| d.home.as_deref().is_some_and(|h| same_dir(&expand_home_path(h, home), &home_dir)))
                .or_else(|| {
                    config_defs.iter().find(|d| {
                        d.home.is_none()
                            && d.session
                                .as_deref()
                                .is_some_and(|s| s.eq_ignore_ascii_case(&expected_session))
                    })
                });

            // 2. Also check herd-local `.env` files (`herd.env`, `.herd.env`, `brain.env`, `inbox.env`).
            let mut local_def: Option<HerdEnvDef> = None;
            for file in ["herd.env", ".herd.env", "brain.env", "inbox.env"] {
                let p = home_dir.join(file);
                if let Ok(text) = std::fs::read_to_string(&p) {
                    let parsed = parse_herd_env(&text);
                    local_def = Some(merge_env(local_def.as_ref(), Some(&parsed)));
                }
            }

            let env = merge_env(cfg_def, local_def.as_ref());

            // 3. Resolve session: `.env` -> existing `~/.config/herdr/sessions/` match -> `Herd-<slug>`.
            let session = env
                .session
                .or_else(|| match_session_from_list(&slug, &herdr_sessions))
                .unwrap_or(expected_session);

            // 4. Resolve brain: `.env` -> `<herd>/.mcp.json` -> `<herd>/Projects/.mcp.json`.
            let brain = if let Some(url) = env.brain_url {
                Some(LocalBrainConfig {
                    name: env.brain_name.unwrap_or_else(|| "gbrain".to_string()),
                    url,
                    required: env.brain_required.unwrap_or(false),
                })
            } else {
                [home_dir.join(".mcp.json"), home_dir.join("Projects").join(".mcp.json")]
                    .into_iter()
                    .find_map(|p| std::fs::read_to_string(p).ok().and_then(|t| parse_mcp_json_brain(&t)))
            };

            // 5. Resolve inbox: explicit HERD_INBOX_ROOT -> HERD_INBOX_ID -> `<herd>/state/inbox`
            //    -> `<herd>/inbox` (with boxes/ or log.jsonl) -> default shared inbox.
            let inbox = if let Some(raw_root) = env.inbox_root.as_deref() {
                if let Some(validated) = safe_under_home(home, raw_root) {
                    classify_inbox_root(home, &validated, env.inbox_id.as_deref())
                } else {
                    LocalInboxConfig {
                        id: "shared".to_string(),
                        root: shared_inbox_root(home),
                        scope: "shared".to_string(),
                    }
                }
            } else if let Some(id) = env.inbox_id.as_deref() {
                if id == "shared" {
                    LocalInboxConfig {
                        id: "shared".to_string(),
                        root: shared_inbox_root(home),
                        scope: "shared".to_string(),
                    }
                } else if id == slug {
                    LocalInboxConfig {
                        id: slug.clone(),
                        root: home_dir.join("state").join("inbox"),
                        scope: "herd".to_string(),
                    }
                } else {
                    LocalInboxConfig {
                        id: id.to_string(),
                        root: named_inboxes_dir(home).join(id),
                        scope: "named".to_string(),
                    }
                }
            } else if home_dir.join("state").join("inbox").is_dir() {
                LocalInboxConfig {
                    id: slug.clone(),
                    root: home_dir.join("state").join("inbox"),
                    scope: "herd".to_string(),
                }
            } else if home_dir.join("inbox").is_dir()
                && (home_dir.join("inbox").join("boxes").is_dir()
                    || home_dir.join("inbox").join("log.jsonl").is_file())
            {
                LocalInboxConfig {
                    id: slug.clone(),
                    root: home_dir.join("inbox"),
                    scope: "herd".to_string(),
                }
            } else {
                LocalInboxConfig {
                    id: "shared".to_string(),
                    root: shared_inbox_root(home),
                    scope: "shared".to_string(),
                }
            };

            let managed = home
                .join(".config")
                .join("herd")
                .join("herds")
                .join(format!("{slug}.env"))
                .is_file();

            LocalHerdMeta {
                slug,
                home_dir,
                session,
                brain,
                inbox,
                managed,
            }
        })
        .collect()
}

/// Run a child process with a wall-clock timeout and bounded output capture.
pub(super) fn run_with_timeout(mut cmd: Command, timeout: Duration) -> Result<(bool, String, String), std::io::Error> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let out_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = stdout_pipe {
            let _ = r.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let err_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = stderr_pipe {
            let _ = r.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait()? {
            Some(st) => break Some(st),
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            None => std::thread::sleep(Duration::from_millis(25)),
        }
    };
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    match status {
        Some(st) => Ok((st.success(), stdout, stderr)),
        None => Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "command timed out")),
    }
}

fn is_loopback_host(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    h == "localhost"
        || h.ends_with(".localhost")
        || h == "127.0.0.1"
        || h == "[::1]"
        || h == "::1"
        || h.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.octets()[0] == 127)
}

/// True when `raw` is a valid HTTP(S) URL whose host targets loopback (`localhost`, `*.localhost`,
/// `127.x.x.x`, `[::1]`). Used by local-only mode to keep only locally running brains.
pub(crate) fn is_local_url(raw: &str) -> bool {
    let Ok(parsed) = brain_client::netpolicy::validate_endpoint(raw.trim(), true) else {
        return false;
    };
    parsed.host_str().is_some_and(is_loopback_host)
}

/// Direct loopback HTTP probe (never routed through `HTTP_PROXY`).
fn probe_loopback_http(host: &str, port: u16, path_and_query: &str) -> bool {
    use std::io::Write;
    use std::net::{TcpStream, ToSocketAddrs};
    let connect_host = if host.starts_with('[') && host.ends_with(']') {
        &host[1..host.len() - 1]
    } else {
        host
    };
    let Ok(addrs) = (connect_host, port).to_socket_addrs() else {
        return false;
    };
    let mut stream = None;
    for addr in addrs {
        if !addr.ip().is_loopback() {
            continue;
        }
        if let Ok(s) = TcpStream::connect_timeout(&addr, BRAIN_PROBE_TIMEOUT) {
            stream = Some(s);
            break;
        }
    }
    let Some(mut s) = stream else {
        return false;
    };
    let _ = s.set_read_timeout(Some(BRAIN_PROBE_TIMEOUT));
    let _ = s.set_write_timeout(Some(BRAIN_PROBE_TIMEOUT));
    let req = format!(
        "POST {path_and_query} HTTP/1.1\r\n\
         Host: {host}:{port}\r\n\
         Accept: application/json, text/event-stream\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n\
         {BRAIN_PROBE_BODY}",
        BRAIN_PROBE_BODY.len()
    );
    if s.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut buf = [0u8; 32];
    match s.read(&mut buf) {
        Ok(n) if n >= 5 => buf[..5].eq_ignore_ascii_case(b"HTTP/"),
        _ => false,
    }
}

/// Probe a local or remote brain MCP endpoint. Any non-gateway HTTP response (200, 401, 405, ...)
/// counts as reachable; connection failure, timeout, or policy rejection does not.
pub(super) fn probe_brain_reachable(url: &str) -> bool {
    let Ok(parsed) = brain_client::netpolicy::validate_endpoint(url, true) else {
        return false;
    };
    if parsed.scheme() == "http" {
        if let (Some(host), Some(port)) = (parsed.host_str(), parsed.port_or_known_default()) {
            if is_loopback_host(host) {
                let pq = match parsed.query() {
                    Some(q) => format!("{}?{q}", parsed.path()),
                    None => parsed.path().to_string(),
                };
                return probe_loopback_http(host, port, &pq);
            }
        }
    }
    let Ok(client) = brain_client::netpolicy::build_http_client(true) else {
        return false;
    };
    let url = url.to_string();
    tauri::async_runtime::block_on(async move {
        match client
            .post(&url)
            .timeout(BRAIN_PROBE_TIMEOUT)
            .header("ngrok-skip-browser-warning", "1")
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json")
            .body(BRAIN_PROBE_BODY)
            .send()
            .await
        {
            Ok(resp) => !matches!(resp.status().as_u16(), 502 | 503 | 504),
            Err(_) => false,
        }
    })
}

fn read_one_herd(meta: &LocalHerdMeta, herdr_bin: Option<&Path>, local_only: bool) -> FleetSnapshot {
    let (agents, service_active, error) = match herdr_bin {
        None => (Vec::new(), false, Some("herdr not installed".to_string())),
        Some(bin) => {
            let mut cmd = Command::new(bin);
            cmd.env("HERDR_SESSION", &meta.session)
                .args(["--session", &meta.session, "agent", "list"]);
            match run_with_timeout(cmd, HERDR_TIMEOUT) {
                Ok((_, stdout, _)) => {
                    let (agents, active) = parse_agents_block(&stdout);
                    let err = (!active).then(|| "herdr server not running".to_string());
                    (agents, active, err)
                }
                Err(e) => (Vec::new(), false, Some(format!("herdr failed: {e}"))),
            }
        }
    };

    // In local-only mode, omit remote brains so Lattice never probes or displays remote endpoints.
    let brain = meta
        .brain
        .as_ref()
        .filter(|b| !local_only || is_local_url(&b.url))
        .map(|b| FleetBrain {
            name: b.name.clone(),
            url: b.url.clone(),
            required: b.required,
            reachable: probe_brain_reachable(&b.url),
            mcp_connected: None,
        });

    FleetSnapshot {
        name: meta.slug.clone(),
        session: meta.session.clone(),
        service_active,
        brain,
        agents,
        error,
        local: true,
        local_managed: meta.managed,
        inbox: Some(FleetInbox {
            id: meta.inbox.id.clone(),
            root: meta.inbox.root.to_string_lossy().into_owned(),
            scope: meta.inbox.scope.clone(),
        }),
    }
}

/// Discover and read every local herd under `$HOME/herd-*` in parallel.
pub(super) fn read_all_local(local_only: bool) -> Vec<(LocalHerdMeta, FleetSnapshot)> {
    let Ok(home) = std::env::var("HOME") else {
        return Vec::new();
    };
    let home = PathBuf::from(home);
    let metas = discover_in(&home);
    if metas.is_empty() {
        return Vec::new();
    }
    let herdr_bin = resolve_binary("herdr", Some(&home));
    let snaps: Vec<FleetSnapshot> = std::thread::scope(|s| {
        let handles: Vec<_> = metas
            .iter()
            .map(|m| {
                let bin = herdr_bin.as_deref();
                s.spawn(move || read_one_herd(m, bin, local_only))
            })
            .collect();
        metas
            .iter()
            .zip(handles)
            .map(|(m, h)| {
                h.join().unwrap_or_else(|_| FleetSnapshot {
                    name: m.slug.clone(),
                    session: m.session.clone(),
                    service_active: false,
                    brain: None,
                    agents: Vec::new(),
                    error: Some("local herd read failed".to_string()),
                    local: true,
                    local_managed: m.managed,
                    inbox: Some(FleetInbox {
                        id: m.inbox.id.clone(),
                        root: m.inbox.root.to_string_lossy().into_owned(),
                        scope: m.inbox.scope.clone(),
                    }),
                })
            })
            .collect()
    });
    metas.into_iter().zip(snaps).collect()
}

/// Choose a unique fleet name for a local herd, appending `-local` only if a remote fleet already
/// claims the same slug. Keeps names <= 64 chars and valid under `valid_name`.
pub(super) fn assign_local_names(
    mut local: Vec<(LocalHerdMeta, FleetSnapshot)>,
    remote_names: &std::collections::HashSet<String>,
) -> (Vec<FleetSnapshot>, HashMap<String, LocalHerdMeta>) {
    let mut by_name = HashMap::new();
    let mut snaps = Vec::with_capacity(local.len());
    for (meta, mut snap) in local.drain(..) {
        let assigned = if remote_names.contains(&meta.slug) {
            let suffix = "-local";
            let max_prefix = 64 - suffix.len();
            let prefix = &meta.slug[..meta.slug.len().min(max_prefix)];
            format!("{prefix}{suffix}")
        } else {
            meta.slug.clone()
        };
        snap.name = assigned.clone();
        by_name.insert(assigned, meta);
        snaps.push(snap);
    }
    snaps.sort_by(|a, b| a.name.cmp(&b.name));
    (snaps, by_name)
}

/// Detailed live view of one local agent's terminal (`herdr agent read`).
pub(super) fn read_agent(session: &str, agent: &str, lines: u32) -> Result<String, AppError> {
    if !valid_session(session) || !valid_name(agent) {
        return Err(AppError::Invalid("fleet/agent name"));
    }
    let home = std::env::var("HOME").ok().map(PathBuf::from);
    let bin = resolve_binary("herdr", home.as_deref())
        .ok_or_else(|| AppError::Io(std::io::Error::other("herdr is not installed")))?;
    let mut cmd = Command::new(bin);
    cmd.env("HERDR_SESSION", session).args([
        "--session",
        session,
        "agent",
        "read",
        agent,
        "--lines",
        &lines.to_string(),
    ]);
    let (_, out, err) = run_with_timeout(cmd, HERDR_TIMEOUT).map_err(AppError::Io)?;
    Ok(if out.trim().is_empty() { err } else { out })
}

/// Why herdr thinks a local agent is idle/working/blocked (`herdr agent explain`).
pub(super) fn explain_agent(session: &str, agent: &str) -> Result<String, AppError> {
    if !valid_session(session) || !valid_name(agent) {
        return Err(AppError::Invalid("fleet/agent name"));
    }
    let home = std::env::var("HOME").ok().map(PathBuf::from);
    let bin = resolve_binary("herdr", home.as_deref())
        .ok_or_else(|| AppError::Io(std::io::Error::other("herdr is not installed")))?;
    let mut cmd = Command::new(bin);
    cmd.env("HERDR_SESSION", session)
        .args(["--session", session, "agent", "explain", agent]);
    let (_, out, err) = run_with_timeout(cmd, HERDR_TIMEOUT).map_err(AppError::Io)?;
    Ok(if out.trim().is_empty() { err } else { out })
}

/// Resolve the local `herdr` command string for attaching to one local agent in Warp.
pub(super) fn local_attach_line(session: &str, agent: &str, herdr_bin: &str) -> Result<String, AppError> {
    if !valid_session(session) || !valid_name(agent) {
        return Err(AppError::Invalid("fleet/agent name"));
    }
    if !safe_bin_path(herdr_bin) {
        return Err(AppError::Invalid("herdr binary path"));
    }
    Ok(format!("HERDR_SESSION={session} {herdr_bin} agent attach {agent}"))
}

pub(super) fn resolve_herdr_path() -> Result<String, AppError> {
    let home = std::env::var("HOME").ok().map(PathBuf::from);
    let bin = resolve_binary("herdr", home.as_deref())
        .ok_or_else(|| AppError::Io(std::io::Error::other("herdr is not installed")))?;
    let s = bin.to_string_lossy().into_owned();
    if !safe_bin_path(&s) {
        return Err(AppError::Invalid("herdr binary path"));
    }
    Ok(s)
}

/// Strip ANSI escape sequences so `claude mcp list` lines can be matched reliably.
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for ch in chars.by_ref() {
                        if ('@'..='~').contains(&ch) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    for ch in chars.by_ref() {
                        if ch == '\x07' {
                            break;
                        }
                    }
                }
                _ => {}
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

/// Parse `claude mcp get <name>` output, inspecting ONLY the `Status:` line.
/// Never reads or retains header/credential lines.
pub(super) fn parse_mcp_get_connected(output: &str) -> bool {
    let clean = strip_ansi(output);
    for line in clean.lines() {
        let trimmed = line.trim();
        let lc = trimmed.to_ascii_lowercase();
        let Some(rest) = lc.strip_prefix("status:") else {
            continue;
        };
        if trimmed.contains('✔') {
            return true;
        }
        return rest.contains("connected")
            && !rest.contains("failed")
            && !rest.contains("disconnected")
            && !rest.contains("needs authentication")
            && !rest.contains("pending approval");
    }
    false
}

/// Build a PATH that preserves existing entries and ensures Homebrew / user bin dirs are available
/// when launched from a macOS `.app` bundle.
pub(super) fn augmented_path(home: Option<&Path>) -> Option<std::ffi::OsString> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for extra in ["/opt/homebrew/bin", "/usr/local/bin"] {
        let p = PathBuf::from(extra);
        if !dirs.contains(&p) {
            dirs.push(p);
        }
    }
    if let Some(h) = home {
        for rel in [".local/bin", ".cargo/bin", ".bun/bin"] {
            let p = h.join(rel);
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }
    std::env::join_paths(dirs).ok()
}

/// Run `claude mcp get <brain_name>` locally in the herd directory to health-check ONLY the herd's
/// brain MCP server (~1s), avoiding `claude mcp list` which health-checks every unrelated server
/// and can stall on slow stdio/npx servers. Output buffers are never logged and are wiped after
/// reading the `Status:` line.
pub(super) fn check_mcp_connected(home_dir: &Path, brain_name: &str, _brain_url: &str) -> Option<bool> {
    if !valid_session(brain_name) {
        return None;
    }
    let home = std::env::var("HOME").ok().map(PathBuf::from);
    let claude = resolve_binary("claude", home.as_deref())?;
    let cwd = if home_dir.join("Projects").join(".mcp.json").is_file() {
        home_dir.join("Projects")
    } else if home_dir.is_dir() {
        home_dir.to_path_buf()
    } else {
        return None;
    };
    let mut cmd = Command::new(claude);
    cmd.current_dir(cwd).args(["mcp", "get", brain_name]);
    if let Some(path) = augmented_path(home.as_deref()) {
        cmd.env("PATH", path);
    }
    let (ok, mut out, mut err) = run_with_timeout(cmd, CLAUDE_MCP_TIMEOUT).ok()?;
    let result = if ok {
        Some(parse_mcp_get_connected(&out))
    } else {
        let combined_lc = format!("{out}\n{err}").to_ascii_lowercase();
        if combined_lc.contains("no mcp server") || combined_lc.contains("not found") {
            Some(false)
        } else {
            None
        }
    };
    // Wipe raw CLI output buffers before drop (claude mcp get prints configured headers).
    // SAFETY: zeroing owned String bytes with 0x00 preserves valid UTF-8.
    unsafe {
        out.as_bytes_mut().fill(0);
        err.as_bytes_mut().fill(0);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::io::{Read, Write};

    #[test]
    fn discovers_local_herds_with_remote_and_local_brains() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();

        // 1. Remote-brain herd configured via ~/.config/herd-team/herds/main.env.
        let team_dir = home.join("herd-team-main");
        std::fs::create_dir_all(&team_dir).unwrap();
        let cfg_dir = home.join(".config/herd-team/herds");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("main.env"),
            format!(
                "HERD_NAME=team\n\
                 HERD_FLEET=main\n\
                 HERD_SESSION=Herd-team-main\n\
                 HERD_HOME={}\n\
                 BRAIN_NAME=team-brain\n\
                 BRAIN_URL=https://brain.example.com/mcp\n\
                 BRAIN_REQUIRED=1\n",
                team_dir.display()
            ),
        )
        .unwrap();

        // 2. Local-brain herd configured via herd-local .herd.env pointing at localhost.
        let lab_dir = home.join("herd-lab");
        std::fs::create_dir_all(&lab_dir).unwrap();
        std::fs::write(
            lab_dir.join(".herd.env"),
            "HERD_SESSION=Herd-lab\n\
             BRAIN_NAME=local-brain\n\
             BRAIN_URL=http://127.0.0.1:8080/mcp\n\
             BRAIN_REQUIRED=0\n\
             SECRET_SHOULD_BE_IGNORED=supersecret\n",
        )
        .unwrap();

        // 3. Local-brain herd configured only via Projects/.mcp.json + herdr session dir.
        let sandbox_dir = home.join("herd-sandbox");
        std::fs::create_dir_all(sandbox_dir.join("Projects")).unwrap();
        std::fs::create_dir_all(home.join(".config/herdr/sessions/Herd-sandbox")).unwrap();
        std::fs::write(
            sandbox_dir.join("Projects/.mcp.json"),
            r#"{"mcpServers":{"my-local-brain":{"type":"http","url":"http://localhost:1606/mcp","headers":{"Authorization":"Bearer secret"}}}}"#,
        )
        .unwrap();

        // 4. Bare herd directory with no brain config.
        std::fs::create_dir_all(home.join("herd-bare")).unwrap();

        // 5. Non-matching entries must be ignored (file, invalid slug, non-herd dir).
        std::fs::write(home.join("herd-not-a-dir"), "x").unwrap();
        std::fs::create_dir_all(home.join("herd-Bad Name")).unwrap();
        std::fs::create_dir_all(home.join("other-dir")).unwrap();

        let found = discover_in(home);
        assert_eq!(
            found.iter().map(|m| m.slug.as_str()).collect::<Vec<_>>(),
            ["bare", "lab", "sandbox", "team-main"]
        );

        assert_eq!(found[0].session, "Herd-bare");
        assert!(found[0].brain.is_none());
        assert!(!found[0].managed);

        assert_eq!(found[1].session, "Herd-lab");
        assert!(!found[1].managed);
        assert_eq!(
            found[1].brain,
            Some(LocalBrainConfig {
                name: "local-brain".into(),
                url: "http://127.0.0.1:8080/mcp".into(),
                required: false,
            })
        );

        assert_eq!(found[2].session, "Herd-sandbox");
        assert_eq!(
            found[2].brain,
            Some(LocalBrainConfig {
                name: "my-local-brain".into(),
                url: "http://localhost:1606/mcp".into(),
                required: false,
            })
        );

        assert_eq!(found[3].session, "Herd-team-main");
        assert!(!found[3].managed);
        assert_eq!(
            found[3].brain,
            Some(LocalBrainConfig {
                name: "team-brain".into(),
                url: "https://brain.example.com/mcp".into(),
                required: true,
            })
        );
    }

    #[test]
    fn env_parser_handles_tilde_home_and_ignores_invalid_values() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let herd = home.join("herd-personal");
        std::fs::create_dir_all(&herd).unwrap();
        std::fs::create_dir_all(home.join(".config/herd/herds")).unwrap();
        std::fs::write(
            home.join(".config/herd/herds/personal.env"),
            "export HERD_HOME=\"~/herd-personal\"\n\
             HERD_SESSION='Herd-personal'\n\
             BRAIN_NAME=gbrain\n\
             BRAIN_URL=\"http://localhost:9000/mcp\" # local\n\
             BRAIN_REQUIRED=true\n",
        )
        .unwrap();

        let found = discover_in(home);
        assert_eq!(found.len(), 1);
        assert!(found[0].managed);
        assert_eq!(found[0].session, "Herd-personal");
        assert_eq!(
            found[0].brain.as_ref().map(|b| (b.name.as_str(), b.url.as_str(), b.required)),
            Some(("gbrain", "http://localhost:9000/mcp", true))
        );
    }

    #[test]
    fn assign_local_names_disambiguates_only_on_remote_collision() {
        let mk = |slug: &str| {
            let meta = LocalHerdMeta {
                slug: slug.into(),
                home_dir: PathBuf::from(format!("/tmp/herd-{slug}")),
                session: format!("Herd-{slug}"),
                brain: None,
                inbox: LocalInboxConfig {
                    id: "shared".into(),
                    root: PathBuf::from("/tmp/.local/share/herd/inbox"),
                    scope: "shared".into(),
                },
                managed: false,
            };
            let snap = FleetSnapshot {
                name: slug.into(),
                session: meta.session.clone(),
                local: true,
                ..Default::default()
            };
            (meta, snap)
        };
        let remote: HashSet<String> = ["personal".into(), "team".into()].into_iter().collect();
        let (snaps, map) = assign_local_names(vec![mk("team-main"), mk("personal")], &remote);
        assert_eq!(
            snaps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["personal-local", "team-main"]
        );
        assert_eq!(map["personal-local"].slug, "personal");
        assert_eq!(map["team-main"].slug, "team-main");
    }

    #[test]
    fn mcp_get_parser_reads_only_status_line() {
        let connected = "team-brain:\n  Scope: User config\n  Status: ✔ Connected\n  Type: http\n  URL: https://brain.example.test/mcp\n";
        assert!(parse_mcp_get_connected(connected));

        let ansi_connected = "team-brain:\n  Status: \x1b[32m✔ Connected\x1b[0m\n";
        assert!(parse_mcp_get_connected(ansi_connected));

        let failed = "local-brain:\n  Status: ✘ Failed to connect\n  Type: http\n";
        assert!(!parse_mcp_get_connected(failed));

        let needs_auth = "local-brain:\n  Status: ! Needs authentication\n";
        assert!(!parse_mcp_get_connected(needs_auth));

        let pending = "gbrain:\n  Status: ⏸ Pending approval (run `claude` to approve)\n";
        assert!(!parse_mcp_get_connected(pending));

        assert!(!parse_mcp_get_connected("no status line here"));
    }

    #[test]
    fn local_attach_line_rejects_bad_inputs() {
        assert_eq!(
            local_attach_line("Herd-team-main", "lead-dev", "/opt/homebrew/bin/herdr").unwrap(),
            "HERDR_SESSION=Herd-team-main /opt/homebrew/bin/herdr agent attach lead-dev"
        );
        assert!(local_attach_line("-evil", "lead-dev", "/opt/homebrew/bin/herdr").is_err());
        assert!(local_attach_line("Herd;rm", "lead-dev", "/opt/homebrew/bin/herdr").is_err());
        assert!(local_attach_line("Herd-ok", "Lead Dev", "/opt/homebrew/bin/herdr").is_err());
        assert!(local_attach_line("Herd-ok", "lead-dev", "/bad path/herdr").is_err());
    }

    #[test]
    fn probe_brain_reachable_handles_loopback_http_and_blocks_metadata() {
        // Metadata IP is always blocked by netpolicy.
        assert!(!probe_brain_reachable("https://169.254.169.254/latest"));
        assert!(!probe_brain_reachable("ftp://localhost:8080/mcp"));

        // Local HTTP server on loopback: any HTTP response (even 401) means reachable.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let srv = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match listener.accept() {
                    Ok((mut conn, _)) => {
                        let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 1024];
                        let _ = conn.read(&mut buf);
                        let _ = conn.write_all(
                            b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                        );
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    _ => break,
                }
            }
        });
        assert!(probe_brain_reachable(&format!("http://127.0.0.1:{port}/mcp")));
        let _ = srv.join();

        // Closed loopback port is unreachable.
        let closed_port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        assert!(!probe_brain_reachable(&format!("http://127.0.0.1:{closed_port}/mcp")));
    }

    #[test]
    fn is_local_url_distinguishes_loopback_from_remote() {
        assert!(is_local_url("http://127.0.0.1:8080/mcp"));
        assert!(is_local_url("http://localhost:1606/mcp"));
        assert!(is_local_url("https://localhost:8443/mcp"));
        assert!(is_local_url("http://[::1]:8080/mcp"));
        assert!(!is_local_url("https://brain.example.com/mcp"));
        assert!(!is_local_url("https://brain.example.org/mcp"));
        assert!(!is_local_url("https://169.254.169.254/latest"));
        assert!(!is_local_url("not-a-url"));
    }

    #[test]
    fn read_one_herd_hides_remote_brain_in_local_only_mode() {
        let remote_meta = LocalHerdMeta {
            slug: "team-main".into(),
            home_dir: PathBuf::from("/nonexistent/herd-team-main"),
            session: "Herd-team-main".into(),
            brain: Some(LocalBrainConfig {
                name: "team-brain".into(),
                url: "https://brain.example.com/mcp".into(),
                required: true,
            }),
            inbox: LocalInboxConfig {
                id: "shared".into(),
                root: PathBuf::from("/nonexistent/.local/share/herd/inbox"),
                scope: "shared".into(),
            },
            managed: true,
        };
        let snap = read_one_herd(&remote_meta, None, true);
        assert!(snap.local);
        assert!(snap.local_managed);
        assert!(snap.brain.is_none(), "remote brain must be omitted in local-only mode");

        let local_meta = LocalHerdMeta {
            slug: "lab".into(),
            home_dir: PathBuf::from("/nonexistent/herd-lab"),
            session: "Herd-lab".into(),
            brain: Some(LocalBrainConfig {
                name: "local-brain".into(),
                url: "http://127.0.0.1:1/mcp".into(),
                required: false,
            }),
            inbox: LocalInboxConfig {
                id: "lab".into(),
                root: PathBuf::from("/nonexistent/herd-lab/state/inbox"),
                scope: "herd".into(),
            },
            managed: false,
        };
        let snap_local = read_one_herd(&local_meta, None, true);
        assert_eq!(
            snap_local.brain.as_ref().map(|b| b.name.as_str()),
            Some("local-brain")
        );
        assert_eq!(snap_local.inbox.as_ref().map(|i| (i.id.as_str(), i.scope.as_str())), Some(("lab", "herd")));
    }

    #[test]
    fn discovers_per_herd_named_and_explicit_inboxes() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();

        std::fs::create_dir_all(home.join("herd-main")).unwrap();
        std::fs::create_dir_all(home.join("herd-flutter/state/inbox/boxes")).unwrap();
        std::fs::create_dir_all(home.join("herd-alpha/inbox")).unwrap();
        std::fs::write(home.join("herd-alpha/inbox/log.jsonl"), "").unwrap();
        std::fs::create_dir_all(home.join("herd-beta")).unwrap();
        std::fs::write(home.join("herd-beta/.herd.env"), "HERD_INBOX_ID=client-x\n").unwrap();
        std::fs::create_dir_all(home.join("herd-gamma/state/inbox")).unwrap();
        std::fs::write(
            home.join("herd-gamma/inbox.env"),
            "HERD_INBOX_ROOT=~/.local/share/herd/inboxes/shared-team\n",
        )
        .unwrap();
        std::fs::create_dir_all(home.join("herd-escape")).unwrap();
        std::fs::write(home.join("herd-escape/.herd.env"), "HERD_INBOX_ROOT=../../etc\n").unwrap();

        let found = discover_in(home);
        let by_slug: HashMap<&str, &LocalInboxConfig> = found.iter().map(|m| (m.slug.as_str(), &m.inbox)).collect();

        assert_eq!(by_slug["main"].id, "shared");
        assert_eq!(by_slug["main"].scope, "shared");
        assert_eq!(by_slug["flutter"].id, "flutter");
        assert_eq!(by_slug["flutter"].scope, "herd");
        assert_eq!(by_slug["flutter"].root, home.join("herd-flutter/state/inbox"));
        assert_eq!(by_slug["alpha"].id, "alpha");
        assert_eq!(by_slug["alpha"].scope, "herd");
        assert_eq!(by_slug["alpha"].root, home.join("herd-alpha/inbox"));
        assert_eq!(by_slug["beta"].id, "client-x");
        assert_eq!(by_slug["beta"].scope, "named");
        assert_eq!(by_slug["beta"].root, named_inboxes_dir(home).join("client-x"));
        assert_eq!(by_slug["gamma"].id, "shared-team");
        assert_eq!(by_slug["gamma"].scope, "named");
        assert_eq!(by_slug["gamma"].root, named_inboxes_dir(home).join("shared-team"));
        assert_eq!(by_slug["escape"].id, "shared");
        assert_eq!(by_slug["escape"].scope, "shared");
    }

    /// Live discovery against real `$HOME/herd-*` on this Mac:
    /// `cargo test --manifest-path src-tauri/Cargo.toml --lib commands::fleet::local::tests::live_read_local -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_read_local() {
        let found = read_all_local(false);
        assert!(!found.is_empty(), "expected at least one local herd under $HOME/herd-*");
        for (meta, snap) in &found {
            let mcp = snap
                .brain
                .as_ref()
                .and_then(|b| check_mcp_connected(&meta.home_dir, &b.name, &b.url));
            eprintln!(
                "local herd {}: home={} session={} active={} agents={} brain={:?} mcp={:?}",
                snap.name,
                meta.home_dir.display(),
                snap.session,
                snap.service_active,
                snap.agents.len(),
                snap.brain.as_ref().map(|b| (&b.name, &b.url, b.reachable)),
                mcp
            );
        }
    }
}
