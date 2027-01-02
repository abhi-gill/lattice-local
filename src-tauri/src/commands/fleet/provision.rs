//! Provisioning and lifecycle actions for local Herdr herds backed by a user-configured fleet repo.
//!
//! Security boundaries:
//! - Never invokes a shell (`sh -c`); runs `git`, `gh`, `bash <script>`, `bin/herd`, and
//!   `bin/herd-team` directly via `Command::new` with validated argv slices.
//! - Validates herd slugs (`[a-z0-9-]`), operator names, role names (against `Teams/team.roles`),
//!   git repo URLs (SSH `git@<host>:<owner>/<repo>.git` or HTTPS `https://<host>/<owner>/<repo>.git`),
//!   and brain endpoints (`brain_client::netpolicy::validate_endpoint`).
//! - Never reads `~/.config/herd/brain.token` or logs/echoes credentials; captured command output
//!   is scrubbed through Lattice's `redact::Registry` and bounded to 4 KiB.

use super::inbox::discover_inboxes_in;
use super::local::{
    augmented_path, named_inboxes_dir, resolve_binary, run_with_timeout, shared_inbox_root,
    unquote_env_value, valid_inbox_id, valid_session,
};
use crate::error::AppError;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use tauri::Url;

pub(super) const KV_REPO_DIR_KEY: &str = "_local_herd_repo_dir";
pub(super) const KV_REPO_URL_KEY: &str = "_local_herd_repo_url";
pub(super) const DEFAULT_BRAIN_NAME: &str = "local-brain";
pub(super) const DEFAULT_BRAIN_URL: &str = "http://127.0.0.1:8080/mcp";

const GIT_CONFIG_TIMEOUT: Duration = Duration::from_secs(3);
const GIT_TIMEOUT: Duration = Duration::from_secs(30);
const PROVISION_TIMEOUT: Duration = Duration::from_secs(25);
const HERD_START_TIMEOUT: Duration = Duration::from_secs(25);
const HERD_STOP_TIMEOUT: Duration = Duration::from_secs(15);
const TEAM_UP_TIMEOUT: Duration = Duration::from_secs(180);
const TEAM_DOWN_TIMEOUT: Duration = Duration::from_secs(25);
const MAX_OUTPUT_BYTES: usize = 4096;

const GIT_SSH_CMD: &str = "ssh -o BatchMode=yes -o StrictHostKeyChecking=accept-new -o ConnectTimeout=10";

/// One role row parsed from `<fleet-repo>/Teams/team.roles`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RosterRole {
    pub name: String,
    pub model: String,
    pub effort: String,
    pub fast: bool,
    pub prompt: String,
}

/// Snapshot of local herd config state exposed to the webview (zero secrets).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalHerdConfigInfo {
    pub repo_slug: String,
    pub repo_url: String,
    pub repo_dir: String,
    pub cloned: bool,
    pub branch: Option<String>,
    pub head_short: Option<String>,
    pub dirty: bool,
    pub roles: Vec<RosterRole>,
    pub default_operator: String,
    pub default_brain_name: String,
    pub default_brain_url: String,
    pub existing_herds: Vec<String>,
    pub herdr_installed: bool,
    pub claude_installed: bool,
}

/// Result of cloning or fast-forward pulling the configured fleet repo.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SyncRepoResult {
    pub config: LocalHerdConfigInfo,
    pub action: String,
    pub note: String,
}

/// Input payload to save the fleet-config git repo URL and/or local checkout path.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetLocalHerdConfigInput {
    pub repo_url: Option<String>,
    pub repo_dir: Option<String>,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateLocalHerdInput {
    pub name: String,
    pub operator: String,
    pub roles: Option<Vec<String>>,
    pub brain_name: Option<String>,
    pub brain_url: Option<String>,
    pub brain_required: Option<bool>,
    pub sync_first: bool,
    pub start_server: bool,
    pub start_team: bool,
}

/// Result returned to the webview after provisioning (and optionally starting) a local herd.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CreateLocalHerdResult {
    pub name: String,
    pub session: String,
    pub home_dir: String,
    pub env_path: String,
    pub sync_note: Option<String>,
    pub started_server: bool,
    pub started_team: bool,
    pub warnings: Vec<String>,
    pub output: String,
}

/// Closed set of lifecycle actions Lattice can run on a managed local herd.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LocalHerdAction {
    Start,
    Stop,
    TeamUp,
    TeamDown,
}

impl LocalHerdAction {
    pub(super) fn parse(s: &str) -> Option<Self> {
        match s {
            "start" => Some(Self::Start),
            "stop" => Some(Self::Stop),
            "team_up" => Some(Self::TeamUp),
            "team_down" => Some(Self::TeamDown),
            _ => None,
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::TeamUp => "team_up",
            Self::TeamDown => "team_down",
        }
    }
}

/// Result returned to the webview after a managed local herd action.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalHerdActionResult {
    pub name: String,
    pub action: String,
    pub output: String,
}

/// Input payload to switch a local herd's configured brain (local or remote).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetLocalHerdBrainInput {
    pub fleet: String,
    pub brain_name: String,
    pub brain_url: String,
    pub required: bool,
}

/// Outcome of switching a local herd's brain.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SetLocalHerdBrainResult {
    pub fleet: String,
    pub brain_name: String,
    pub brain_url: String,
    pub required: bool,
    pub env_path: String,
}

/// Input payload to switch a local herd's configured inbox (`shared`, `herd`, or `named`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetLocalHerdInboxInput {
    pub fleet: String,
    pub inbox_id: String,
    /// Optional explicit scope mode: `shared` | `herd` | `named`.
    pub mode: Option<String>,
}

/// Outcome of switching a local herd's inbox.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SetLocalHerdInboxResult {
    pub fleet: String,
    pub inbox_id: String,
    pub inbox_root: String,
    pub scope: String,
    pub env_path: String,
    pub note: Option<String>,
}

/// Valid herd slug matching `provision-local.sh`: `[a-z0-9][a-z0-9-]{0,47}`.
pub(super) fn valid_herd_slug(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 48
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// Valid operator display name: non-empty after trim, <= 80 chars, no quotes or shell metachars
/// (since `provision-local.sh` embeds it with `sed` and in `.env` double quotes).
pub(super) fn valid_operator(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty()
        && t.len() <= 80
        && t.chars().all(|c| {
            !c.is_control()
                && !matches!(
                    c,
                    '"' | '\'' | '\\' | '$' | '`' | '|' | '&' | ';' | '<' | '>'
                )
        })
}

/// Parse `Teams/team.roles` (`name|model|effort|fast|prompt`), returning `(parsed_role, raw_line)`.
pub(super) fn parse_team_roles(text: &str) -> Vec<(RosterRole, String)> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = trimmed.splitn(5, '|').collect();
        if parts.is_empty() {
            continue;
        }
        let name = parts[0].trim();
        if name.is_empty() {
            continue;
        }
        let model = parts.get(1).map(|s| s.trim()).unwrap_or("").to_string();
        let effort = parts.get(2).map(|s| s.trim()).unwrap_or("-").to_string();
        let fast = parts.get(3).is_some_and(|s| s.trim().eq_ignore_ascii_case("fast"));
        let prompt = parts.get(4).map(|s| s.trim()).unwrap_or("-").to_string();
        out.push((
            RosterRole {
                name: name.to_string(),
                model,
                effort,
                fast,
                prompt,
            },
            trimmed.to_string(),
        ));
    }
    out
}

fn has_no_parent_traversal(p: &Path) -> bool {
    !p.components().any(|c| matches!(c, Component::ParentDir))
}

fn is_valid_repo_dir(p: &Path) -> bool {
    p.join("provision-local.sh").is_file() || p.join(".git").exists()
}

/// Validate a fleet-config git repo URL (SSH `git@host:owner/repo[.git]` or HTTPS `https://host/owner/repo[.git]`).
/// Rejects whitespace, control characters, leading dashes, userinfo in HTTPS, and `..` segments.
pub(super) fn validate_repo_url(raw: &str) -> Result<String, AppError> {
    let s = raw.trim();
    if s.is_empty()
        || s.len() > 256
        || s.starts_with('-')
        || s.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(AppError::Invalid("fleet repo URL"));
    }
    if let Some(rest) = s.strip_prefix("git@") {
        let Some((host, path)) = rest.split_once(':') else {
            return Err(AppError::Invalid("fleet repo URL"));
        };
        let host_ok = !host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
        let path_ok = valid_repo_path(path);
        if !host_ok || !path_ok {
            return Err(AppError::Invalid("fleet repo URL"));
        }
        return Ok(s.to_string());
    }
    if s.starts_with("https://") {
        let Ok(url) = Url::parse(s) else {
            return Err(AppError::Invalid("fleet repo URL"));
        };
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(AppError::Invalid("fleet repo URL"));
        }
        let path = url.path().trim_start_matches('/');
        if url.host_str().is_none() || !valid_repo_path(path) {
            return Err(AppError::Invalid("fleet repo URL"));
        }
        return Ok(s.to_string());
    }
    Err(AppError::Invalid("fleet repo URL"))
}

fn valid_repo_path(path: &str) -> bool {
    let clean = path.strip_suffix(".git").unwrap_or(path);
    let parts: Vec<&str> = clean.split('/').collect();
    parts.len() == 2
        && parts.iter().all(|p| {
            !p.is_empty()
                && *p != "."
                && *p != ".."
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
}

/// Extract `owner/repo` slug from a validated git repo URL, or `""` if none.
pub(super) fn repo_slug_from_url(url: &str) -> String {
    let path = if let Some(rest) = url.strip_prefix("git@") {
        rest.split_once(':').map(|(_, p)| p).unwrap_or("")
    } else if let Ok(parsed) = Url::parse(url) {
        let p = parsed.path().trim_start_matches('/');
        return p.strip_suffix(".git").unwrap_or(p).to_string();
    } else {
        return String::new();
    };
    path.strip_suffix(".git").unwrap_or(path).to_string()
}

fn github_slug_from_url(url: &str) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("git@github.com:") || lower.starts_with("https://github.com/") {
        let slug = repo_slug_from_url(url);
        (!slug.is_empty()).then_some(slug)
    } else {
        None
    }
}

/// Normalize an optional stored repo URL; returns `None` when unset or invalid.
pub(super) fn resolve_repo_url(saved: Option<&str>) -> Option<String> {
    let raw = saved?.trim();
    if raw.is_empty() {
        return None;
    }
    validate_repo_url(raw).ok()
}

/// Validate a local fleet-config checkout path override (must stay strictly under `home` without `..`).
pub(super) fn validate_repo_dir_override(home: &Path, raw: &str) -> Result<PathBuf, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(AppError::Invalid("fleet repo path"));
    }
    let candidate = if let Some(rest) = trimmed.strip_prefix("~/") {
        home.join(rest)
    } else {
        let p = PathBuf::from(trimmed);
        if p.is_absolute() {
            p
        } else {
            home.join(p)
        }
    };
    if !has_no_parent_traversal(&candidate) || !candidate.starts_with(home) || candidate == home {
        return Err(AppError::Invalid("fleet repo path must be inside your home directory"));
    }
    Ok(candidate)
}

/// Locate the fleet-config checkout under `home`:
/// 1. Saved KV override (only accepted if under `home` without `..`),
/// 2. Parent of `~/.local/bin/herd` symlink if it points at `<repo>/bin/herd` with `provision-local.sh`,
/// 3. Preferred local checkouts `$HOME/Github/herdr-fleet-local` / `$HOME/herdr-fleet-local`,
/// 4. Legacy fallbacks `$HOME/Github/herd-fleet` / `$HOME/herd-fleet`,
/// 5. Default clone target `$HOME/Github/herdr-fleet-local`.
pub(super) fn resolve_repo_dir(home: &Path, saved_override: Option<&str>) -> PathBuf {
    if let Some(raw) = saved_override.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(resolved) = validate_repo_dir_override(home, raw) {
            return resolved;
        }
    }

    let symlink = home.join(".local").join("bin").join("herd");
    if let Ok(target) = std::fs::read_link(&symlink) {
        let abs = if target.is_absolute() {
            target
        } else {
            symlink.parent().unwrap_or(home).join(target)
        };
        if let Some(bin_dir) = abs.parent() {
            if bin_dir.file_name().is_some_and(|n| n == "bin") {
                if let Some(repo) = bin_dir.parent() {
                    if repo.join("provision-local.sh").is_file() {
                        return repo.to_path_buf();
                    }
                }
            }
        }
    }

    let preferred_github = home.join("Github").join("herdr-fleet-local");
    if is_valid_repo_dir(&preferred_github) {
        return preferred_github;
    }

    let preferred_home = home.join("herdr-fleet-local");
    if is_valid_repo_dir(&preferred_home) {
        return preferred_home;
    }

    let legacy_github = home.join("Github").join("herd-fleet");
    if is_valid_repo_dir(&legacy_github) {
        return legacy_github;
    }

    let legacy_home = home.join("herd-fleet");
    if is_valid_repo_dir(&legacy_home) {
        return legacy_home;
    }

    preferred_github
}

/// Read `HERD_OPERATOR` from an existing `~/.config/herd/herds/*.env` without shell execution, or
/// fall back to `git config --get user.name`.
pub(super) fn detect_default_operator(home: &Path) -> String {
    let defs_dir = home.join(".config").join("herd").join("herds");
    if let Ok(entries) = std::fs::read_dir(&defs_dir) {
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|ext| ext == "env"))
            .collect();
        files.sort();
        for p in files {
            if let Ok(text) = std::fs::read_to_string(&p) {
                for raw in text.lines() {
                    let line = raw.trim();
                    let line = line.strip_prefix("export ").map(str::trim_start).unwrap_or(line);
                    if let Some((k, v)) = line.split_once('=') {
                        if k.trim() == "HERD_OPERATOR" {
                            let val = unquote_env_value(v);
                            if valid_operator(&val) {
                                return val;
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(git) = resolve_binary("git", Some(home)) {
        let mut cmd = Command::new(git);
        cmd.env("HOME", home).args(["config", "--get", "user.name"]);
        if let Some(path) = augmented_path(Some(home)) {
            cmd.env("PATH", path);
        }
        if let Ok((true, out, _)) = run_with_timeout(cmd, GIT_CONFIG_TIMEOUT) {
            let trimmed = out.trim().to_string();
            if valid_operator(&trimmed) {
                return trimmed;
            }
        }
    }

    String::new()
}

/// Union of `$HOME/herd-<slug>` directory slugs and `~/.config/herd/herds/<slug>.env` names.
pub(super) fn list_existing_herd_names(home: &Path) -> Vec<String> {
    let mut names = BTreeSet::new();
    if let Ok(entries) = std::fs::read_dir(home) {
        for e in entries.flatten() {
            if !e.path().is_dir() {
                continue;
            }
            let fname = e.file_name();
            if let Some(slug) = fname.to_string_lossy().strip_prefix("herd-") {
                if !slug.is_empty() {
                    names.insert(slug.to_string());
                }
            }
        }
    }
    let defs_dir = home.join(".config").join("herd").join("herds");
    if let Ok(entries) = std::fs::read_dir(&defs_dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_file() && p.extension().is_some_and(|ext| ext == "env") {
                if let Some(stem) = p.file_stem() {
                    let s = stem.to_string_lossy();
                    if !s.is_empty() {
                        names.insert(s.into_owned());
                    }
                }
            }
        }
    }
    names.into_iter().collect()
}

/// Build a direct process invocation with `HOME`, `<repo_dir>/bin` on `PATH`, and `GIT_TERMINAL_PROMPT=0`.
fn cmd_with_env(bin: &Path, home: &Path, repo_dir: &Path) -> Command {
    let mut cmd = Command::new(bin);
    cmd.env("HOME", home)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_SSH_COMMAND", GIT_SSH_CMD);
    let mut path_parts = vec![repo_dir.join("bin")];
    if let Some(aug) = augmented_path(Some(home)) {
        path_parts.extend(std::env::split_paths(&aug));
    }
    if let Ok(joined) = std::env::join_paths(path_parts) {
        cmd.env("PATH", joined);
    }
    cmd
}

fn inspect_git(home: &Path, repo_dir: &Path) -> (Option<String>, Option<String>, bool) {
    if !repo_dir.join(".git").exists() {
        return (None, None, false);
    }
    let Some(git) = resolve_binary("git", Some(home)) else {
        return (None, None, false);
    };

    let mut branch_cmd = cmd_with_env(&git, home, repo_dir);
    branch_cmd.args(["-C", &repo_dir.to_string_lossy(), "rev-parse", "--abbrev-ref", "HEAD"]);
    let branch = run_with_timeout(branch_cmd, GIT_CONFIG_TIMEOUT)
        .ok()
        .filter(|(ok, _, _)| *ok)
        .map(|(_, out, _)| out.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut rev_cmd = cmd_with_env(&git, home, repo_dir);
    rev_cmd.args(["-C", &repo_dir.to_string_lossy(), "rev-parse", "--short", "HEAD"]);
    let head_short = run_with_timeout(rev_cmd, GIT_CONFIG_TIMEOUT)
        .ok()
        .filter(|(ok, _, _)| *ok)
        .map(|(_, out, _)| out.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut status_cmd = cmd_with_env(&git, home, repo_dir);
    status_cmd.args(["-C", &repo_dir.to_string_lossy(), "status", "--porcelain"]);
    let dirty = run_with_timeout(status_cmd, GIT_CONFIG_TIMEOUT)
        .ok()
        .is_some_and(|(ok, out, _)| ok && !out.trim().is_empty());

    (branch, head_short, dirty)
}

pub(super) fn inspect_config_in(
    home: &Path,
    repo_dir: &Path,
    repo_url: Option<&str>,
) -> LocalHerdConfigInfo {
    let cloned = repo_dir.join("provision-local.sh").is_file();
    let (branch, head_short, dirty) = inspect_git(home, repo_dir);
    let roles = std::fs::read_to_string(repo_dir.join("Teams").join("team.roles"))
        .map(|text| parse_team_roles(&text).into_iter().map(|(r, _)| r).collect())
        .unwrap_or_default();
    let url_str = repo_url.unwrap_or("").to_string();
    let repo_slug = if url_str.is_empty() {
        String::new()
    } else {
        repo_slug_from_url(&url_str)
    };
    LocalHerdConfigInfo {
        repo_slug,
        repo_url: url_str,
        repo_dir: repo_dir.to_string_lossy().into_owned(),
        cloned,
        branch,
        head_short,
        dirty,
        roles,
        default_operator: detect_default_operator(home),
        default_brain_name: DEFAULT_BRAIN_NAME.to_string(),
        default_brain_url: DEFAULT_BRAIN_URL.to_string(),
        existing_herds: list_existing_herd_names(home),
        herdr_installed: resolve_binary("herdr", Some(home)).is_some(),
        claude_installed: resolve_binary("claude", Some(home)).is_some(),
    }
}

fn first_error_line(stderr: &str, stdout: &str, fallback: &str) -> String {
    stderr
        .lines()
        .chain(stdout.lines())
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

fn bound_and_redact(raw: &str, redact_fn: &impl Fn(&str) -> String) -> String {
    let mut s = raw.trim().to_string();
    if s.len() > MAX_OUTPUT_BYTES {
        let mut idx = MAX_OUTPUT_BYTES;
        while idx > 0 && !s.is_char_boundary(idx) {
            idx -= 1;
        }
        s.truncate(idx);
        s.push_str("\n…(truncated)");
    }
    redact_fn(&s)
}

fn combine_output(stdout: &str, stderr: &str) -> String {
    match (stdout.trim(), stderr.trim()) {
        ("", "") => String::new(),
        (o, "") => o.to_string(),
        ("", e) => e.to_string(),
        (o, e) => format!("{o}\n{e}"),
    }
}

/// Clone the configured fleet-config repo if missing, or fast-forward pull if clean.
/// When `strict == false` and a local checkout already exists, offline pull errors degrade to a
/// non-fatal `("offline", ...)` note so creation still succeeds.
pub(super) fn sync_repo_in(
    home: &Path,
    repo_dir: &Path,
    repo_url: Option<&str>,
    strict: bool,
) -> Result<(String, String), AppError> {
    let git = resolve_binary("git", Some(home))
        .ok_or_else(|| AppError::Io(std::io::Error::other("git is not installed")))?;

    if !repo_dir.join(".git").exists() {
        let Some(url) = repo_url.map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(AppError::Invalid(
                "set a fleet-config git repo URL or local checkout path first",
            ));
        };
        let valid_url = validate_repo_url(url)?;
        let slug = repo_slug_from_url(&valid_url);
        if let Some(parent) = repo_dir.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut clone_cmd = cmd_with_env(&git, home, repo_dir);
        clone_cmd.args(["clone", "--", &valid_url, &repo_dir.to_string_lossy()]);
        let ssh_res = run_with_timeout(clone_cmd, GIT_TIMEOUT);
        if let Ok((true, out, _)) = ssh_res {
            let note = first_error_line(&out, "", &format!("cloned {slug}"));
            return Ok(("cloned".to_string(), note));
        }

        // Fall back to `gh repo clone` if SSH failed and the URL targets GitHub.
        if let (Some(gh_slug), Some(gh)) = (github_slug_from_url(&valid_url), resolve_binary("gh", Some(home))) {
            let mut gh_cmd = cmd_with_env(&gh, home, repo_dir);
            gh_cmd.args(["repo", "clone", &gh_slug, &repo_dir.to_string_lossy()]);
            if let Ok((true, out, _)) = run_with_timeout(gh_cmd, GIT_TIMEOUT) {
                let note = first_error_line(&out, "", &format!("cloned {gh_slug} via gh"));
                return Ok(("cloned".to_string(), note));
            }
        }

        let err_msg = match ssh_res {
            Ok((_, out, err)) => first_error_line(&err, &out, "git clone failed"),
            Err(e) => e.to_string(),
        };
        return Err(AppError::Io(std::io::Error::other(format!(
            "could not clone {slug}: {err_msg}"
        ))));
    }

    let label = repo_url
        .map(repo_slug_from_url)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "fleet repo".to_string());

    let mut status_cmd = cmd_with_env(&git, home, repo_dir);
    status_cmd.args(["-C", &repo_dir.to_string_lossy(), "status", "--porcelain"]);
    match run_with_timeout(status_cmd, GIT_CONFIG_TIMEOUT) {
        Ok((true, out, _)) if !out.trim().is_empty() => {
            return Ok((
                "skipped".to_string(),
                "local checkout has uncommitted changes; using local files".to_string(),
            ));
        }
        Ok((false, out, err)) => {
            let msg = first_error_line(&err, &out, "git status failed");
            if !strict && repo_dir.join("provision-local.sh").is_file() {
                return Ok(("offline".to_string(), format!("using local checkout ({msg})")));
            }
            return Err(AppError::Io(std::io::Error::other(msg)));
        }
        Err(e) => {
            if !strict && repo_dir.join("provision-local.sh").is_file() {
                return Ok(("offline".to_string(), format!("using local checkout ({e})")));
            }
            return Err(AppError::Io(e));
        }
        Ok((true, _, _)) => {}
    }

    let mut pull_cmd = cmd_with_env(&git, home, repo_dir);
    pull_cmd.args(["-C", &repo_dir.to_string_lossy(), "pull", "--ff-only"]);
    match run_with_timeout(pull_cmd, GIT_TIMEOUT) {
        Ok((true, out, _)) => {
            let trimmed = out.trim();
            let note = if trimmed.is_empty() {
                "up to date".to_string()
            } else {
                first_error_line(trimmed, "", "pulled latest changes")
            };
            Ok(("pulled".to_string(), note))
        }
        Ok((false, out, err)) => {
            let msg = first_error_line(&err, &out, "git pull failed");
            if !strict && repo_dir.join("provision-local.sh").is_file() {
                Ok(("offline".to_string(), format!("using local checkout ({msg})")))
            } else {
                Err(AppError::Io(std::io::Error::other(format!(
                    "could not pull {label}: {msg}"
                ))))
            }
        }
        Err(e) => {
            if !strict && repo_dir.join("provision-local.sh").is_file() {
                Ok(("offline".to_string(), format!("using local checkout ({e})")))
            } else {
                Err(AppError::Io(e))
            }
        }
    }
}

/// Update (or create) `BRAIN_NAME`, `BRAIN_URL`, and `BRAIN_REQUIRED` in an `.env` file
/// atomically (mode `0600` on unix), preserving all other keys.
pub(super) fn rewrite_env_brain(env_path: &Path, name: &str, url: &str, required: bool) -> Result<(), AppError> {
    if let Some(parent) = env_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let existing = match std::fs::read_to_string(env_path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(AppError::Io(e)),
    };
    let req_str = if required { "1" } else { "0" };

    let mut saw_name = false;
    let mut saw_url = false;
    let mut saw_req = false;
    let mut lines: Vec<String> = existing
        .lines()
        .map(|raw| {
            let t = raw.trim_start();
            if t.starts_with("BRAIN_NAME=") {
                saw_name = true;
                format!("BRAIN_NAME={name}")
            } else if t.starts_with("BRAIN_URL=") {
                saw_url = true;
                format!("BRAIN_URL={url}")
            } else if t.starts_with("BRAIN_REQUIRED=") {
                saw_req = true;
                format!("BRAIN_REQUIRED={req_str}")
            } else {
                raw.to_string()
            }
        })
        .collect();

    if !saw_name {
        lines.push(format!("BRAIN_NAME={name}"));
    }
    if !saw_url {
        lines.push(format!("BRAIN_URL={url}"));
    }
    if !saw_req {
        lines.push(format!("BRAIN_REQUIRED={req_str}"));
    }

    let mut content = lines.join("\n");
    content.push('\n');

    vault_fs::atomic_write(env_path, content.as_bytes()).map_err(AppError::from)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(env_path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// RAII temporary roster file removed automatically when provisioning finishes or fails.
struct TempRosterFile(PathBuf);

impl TempRosterFile {
    fn create(contents: &str) -> Result<Self, AppError> {
        use std::io::Write;
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir();
        let pid = std::process::id();
        for _ in 0..32 {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!("lattice-roster-{pid}-{n}.roles"));
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            match opts.open(&path) {
                Ok(mut f) => {
                    f.write_all(contents.as_bytes())?;
                    f.flush()?;
                    return Ok(Self(path));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(AppError::Io(e)),
            }
        }
        Err(AppError::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "could not allocate temporary roster file",
        )))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempRosterFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Check whether a herd-local env file already declares any `BRAIN_*` override key.
fn has_brain_override_key(text: &str) -> bool {
    text.lines().any(|raw| {
        let t = raw.trim_start();
        let t = t.strip_prefix("export ").map(str::trim_start).unwrap_or(t);
        t.starts_with("BRAIN_NAME=") || t.starts_with("BRAIN_URL=") || t.starts_with("BRAIN_REQUIRED=")
    })
}

/// Switch a local herd's brain (local loopback or remote HTTPS).
///
/// For managed herds (`~/.config/herd/herds/<slug>.env` exists), updates that file AND any
/// herd-local `herd.env` / `.herd.env` / `brain.env` that already declares a `BRAIN_*` key so
/// a local override cannot shadow the switch. For unmanaged local herds, creates or updates
/// `<home_dir>/.herd.env`.
pub(super) fn set_herd_brain_in(
    home: &Path,
    fleet: &str,
    slug: &str,
    home_dir: &Path,
    brain_name: &str,
    brain_url: &str,
    required: bool,
) -> Result<SetLocalHerdBrainResult, AppError> {
    let name = brain_name.trim();
    if !valid_session(name) {
        return Err(AppError::Invalid("brain name"));
    }
    let normalized_url = normalize_and_validate_brain_url(brain_url)?;

    let managed_env = home
        .join(".config")
        .join("herd")
        .join("herds")
        .join(format!("{slug}.env"));

    let primary_path = if managed_env.is_file() {
        rewrite_env_brain(&managed_env, name, &normalized_url, required)?;
        // Also update any shadowing herd-local override file that already sets BRAIN_*.
        for file in ["herd.env", ".herd.env", "brain.env"] {
            let p = home_dir.join(file);
            if p.is_file() {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    if has_brain_override_key(&text) {
                        rewrite_env_brain(&p, name, &normalized_url, required)?;
                    }
                }
            }
        }
        managed_env
    } else {
        let local_env = home_dir.join(".herd.env");
        rewrite_env_brain(&local_env, name, &normalized_url, required)?;
        for file in ["herd.env", "brain.env"] {
            let p = home_dir.join(file);
            if p.is_file() {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    if has_brain_override_key(&text) {
                        rewrite_env_brain(&p, name, &normalized_url, required)?;
                    }
                }
            }
        }
        local_env
    };

    Ok(SetLocalHerdBrainResult {
        fleet: fleet.to_string(),
        brain_name: name.to_string(),
        brain_url: normalized_url,
        required,
        env_path: primary_path.to_string_lossy().into_owned(),
    })
}

/// Update (or create) `HERD_INBOX_ID` and `HERD_INBOX_ROOT` in an `.env` file atomically
/// (mode `0600` on unix), preserving all other keys.
pub(super) fn rewrite_env_inbox(env_path: &Path, inbox_id: &str, inbox_root: &str) -> Result<(), AppError> {
    if let Some(parent) = env_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let existing = match std::fs::read_to_string(env_path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(AppError::Io(e)),
    };

    let mut saw_id = false;
    let mut saw_root = false;
    let mut lines: Vec<String> = existing
        .lines()
        .map(|raw| {
            let t = raw.trim_start();
            if t.starts_with("HERD_INBOX_ID=") {
                saw_id = true;
                format!("HERD_INBOX_ID={inbox_id}")
            } else if t.starts_with("HERD_INBOX_ROOT=") {
                saw_root = true;
                format!("HERD_INBOX_ROOT=\"{inbox_root}\"")
            } else {
                raw.to_string()
            }
        })
        .collect();

    if !saw_id {
        lines.push(format!("HERD_INBOX_ID={inbox_id}"));
    }
    if !saw_root {
        lines.push(format!("HERD_INBOX_ROOT=\"{inbox_root}\""));
    }

    let mut content = lines.join("\n");
    content.push('\n');

    vault_fs::atomic_write(env_path, content.as_bytes()).map_err(AppError::from)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(env_path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Check whether a herd-local env file already declares any `HERD_INBOX_*` override key.
fn has_inbox_override_key(text: &str) -> bool {
    text.lines().any(|raw| {
        let t = raw.trim_start();
        let t = t.strip_prefix("export ").map(str::trim_start).unwrap_or(t);
        t.starts_with("HERD_INBOX_ID=") || t.starts_with("HERD_INBOX_ROOT=")
    })
}

/// Switch a local herd's inbox (`shared`, dedicated per-herd `<home_dir>/state/inbox`, or named).
pub(super) fn set_herd_inbox_in(
    home: &Path,
    fleet: &str,
    slug: &str,
    home_dir: &Path,
    raw_inbox_id: &str,
    mode: Option<&str>,
) -> Result<SetLocalHerdInboxResult, AppError> {
    let inbox_id = raw_inbox_id.trim();
    if !valid_inbox_id(inbox_id) {
        return Err(AppError::Invalid("inbox id (lowercase letters, digits, dashes)"));
    }
    let clean_mode = match mode.map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some("shared") => Some("shared"),
        Some("herd") => Some("herd"),
        Some("named") => Some("named"),
        Some(_) => return Err(AppError::Invalid("inbox mode")),
    };

    let (target_id, target_root, scope) = if clean_mode == Some("shared") || (clean_mode.is_none() && inbox_id == "shared") {
        ("shared".to_string(), shared_inbox_root(home), "shared".to_string())
    } else if clean_mode == Some("herd") {
        (slug.to_string(), home_dir.join("state").join("inbox"), "herd".to_string())
    } else if let Some(found) = discover_inboxes_in(home).into_iter().find(|ib| ib.id == inbox_id) {
        (found.id, found.root, found.scope)
    } else if inbox_id == slug {
        (slug.to_string(), home_dir.join("state").join("inbox"), "herd".to_string())
    } else {
        (inbox_id.to_string(), named_inboxes_dir(home).join(inbox_id), "named".to_string())
    };

    if scope != "shared" {
        let boxes_dir = target_root.join("boxes");
        std::fs::create_dir_all(&boxes_dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&target_root, std::fs::Permissions::from_mode(0o700));
            let _ = std::fs::set_permissions(&boxes_dir, std::fs::Permissions::from_mode(0o700));
        }
    }

    let root_str = target_root.to_string_lossy().into_owned();
    let managed_env = home
        .join(".config")
        .join("herd")
        .join("herds")
        .join(format!("{slug}.env"));

    let primary_path = if managed_env.is_file() {
        rewrite_env_inbox(&managed_env, &target_id, &root_str)?;
        for file in ["herd.env", ".herd.env", "inbox.env"] {
            let p = home_dir.join(file);
            if p.is_file() {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    if has_inbox_override_key(&text) {
                        rewrite_env_inbox(&p, &target_id, &root_str)?;
                    }
                }
            }
        }
        managed_env
    } else {
        let local_env = home_dir.join(".herd.env");
        rewrite_env_inbox(&local_env, &target_id, &root_str)?;
        for file in ["herd.env", "inbox.env"] {
            let p = home_dir.join(file);
            if p.is_file() {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    if has_inbox_override_key(&text) {
                        rewrite_env_inbox(&p, &target_id, &root_str)?;
                    }
                }
            }
        }
        local_env
    };

    let note = if home_dir.join("bin").join("herd-inbox").exists() {
        Some("This herd has a custom bin/herd-inbox wrapper; update it or restart agents if it overrides HERD_INBOX_ROOT.".to_string())
    } else {
        None
    };

    Ok(SetLocalHerdInboxResult {
        fleet: fleet.to_string(),
        inbox_id: target_id,
        inbox_root: root_str,
        scope,
        env_path: primary_path.to_string_lossy().into_owned(),
        note,
    })
}

/// Normalize a brain URL in the same way `bin/herd-brain set-url` does (`/mcp` suffix), and
/// validate it against `brain_client::netpolicy::validate_endpoint(..., true)`.
fn normalize_and_validate_brain_url(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Invalid("brain URL"));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(AppError::Invalid("brain URL"));
    }
    let parsed = brain_client::netpolicy::validate_endpoint(trimmed, true)
        .map_err(|_| AppError::Invalid("brain URL"))?;
    let path = parsed.path().trim_end_matches('/');
    if path.ends_with("/mcp") {
        Ok(trimmed.to_string())
    } else {
        Ok(format!("{}/mcp", trimmed.trim_end_matches('/')))
    }
}

/// Build a custom roster temp file from selected role names against `Teams/team.roles`.
/// Returns `Ok(None)` when the selection covers the entire default roster in order.
fn build_custom_roster_if_needed(
    team_roles_path: &Path,
    selected: Option<&[String]>,
) -> Result<Option<TempRosterFile>, AppError> {
    let Some(selected) = selected else {
        return Ok(None);
    };
    if selected.is_empty() {
        return Err(AppError::Invalid("select at least one role"));
    }
    let text = std::fs::read_to_string(team_roles_path)?;
    let parsed = parse_team_roles(&text);
    if parsed.is_empty() {
        return Err(AppError::Io(std::io::Error::other("Teams/team.roles is empty")));
    }

    let by_name: HashMap<&str, &str> = parsed
        .iter()
        .map(|(r, line)| (r.name.as_str(), line.as_str()))
        .collect();

    let mut chosen_lines = Vec::with_capacity(selected.len());
    let mut seen = std::collections::HashSet::new();
    for raw_name in selected {
        let role_name = raw_name.trim();
        if !seen.insert(role_name) {
            continue;
        }
        let line = by_name
            .get(role_name)
            .ok_or(AppError::Invalid("unknown role in roster"))?;
        chosen_lines.push(*line);
    }
    if chosen_lines.is_empty() {
        return Err(AppError::Invalid("select at least one role"));
    }

    let all_names: Vec<&str> = parsed.iter().map(|(r, _)| r.name.as_str()).collect();
    if chosen_lines.len() == all_names.len() && parsed.iter().all(|(r, _)| seen.contains(r.name.as_str())) {
        return Ok(None);
    }

    let mut contents = String::from("# Generated by Lattice\n");
    for line in chosen_lines {
        contents.push_str(line);
        contents.push('\n');
    }
    Ok(Some(TempRosterFile::create(&contents)?))
}

pub(super) fn create_herd_in(
    home: &Path,
    repo_dir: &Path,
    repo_url: Option<&str>,
    input: CreateLocalHerdInput,
    redact_fn: impl Fn(&str) -> String,
) -> Result<CreateLocalHerdResult, AppError> {
    let name = input.name.trim().to_string();
    if !valid_herd_slug(&name) {
        return Err(AppError::Invalid("herd name (lowercase letters, digits, dashes)"));
    }
    let operator = input.operator.trim().to_string();
    if !valid_operator(&operator) {
        return Err(AppError::Invalid("operator name"));
    }

    let brain_name = match input.brain_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(n) => {
            if !valid_session(n) {
                return Err(AppError::Invalid("brain name"));
            }
            Some(n.to_string())
        }
        None => None,
    };
    let brain_url = match input.brain_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(u) => Some(normalize_and_validate_brain_url(u)?),
        None => None,
    };

    let home_dir = home.join(format!("herd-{name}"));
    let env_path = home
        .join(".config")
        .join("herd")
        .join("herds")
        .join(format!("{name}.env"));
    if home_dir.exists() || env_path.exists() {
        return Err(AppError::Exists);
    }

    let script_path = repo_dir.join("provision-local.sh");
    let needs_clone = !script_path.is_file();
    let sync_note = if input.sync_first || needs_clone {
        let (_, note) = sync_repo_in(home, repo_dir, repo_url, needs_clone)?;
        Some(note)
    } else {
        None
    };

    if !script_path.is_file() {
        return Err(AppError::Io(std::io::Error::other(format!(
            "provision-local.sh not found in {}",
            repo_dir.display()
        ))));
    }

    let roster_tmp = build_custom_roster_if_needed(
        &repo_dir.join("Teams").join("team.roles"),
        input.roles.as_deref(),
    )?;

    let bash = resolve_binary("bash", Some(home)).unwrap_or_else(|| PathBuf::from("/bin/bash"));
    let mut cmd = cmd_with_env(&bash, home, repo_dir);
    cmd.arg(&script_path)
        .arg(&name)
        .args(["--operator", &operator]);
    if let Some(ref tmp) = roster_tmp {
        cmd.arg("--roster").arg(tmp.path());
    }

    let (ok, stdout, stderr) = run_with_timeout(cmd, PROVISION_TIMEOUT)?;
    let mut log_buf = combine_output(&stdout, &stderr);
    if !ok {
        return Err(AppError::Io(std::io::Error::other(format!(
            "provision-local.sh failed: {}",
            bound_and_redact(&log_buf, &redact_fn)
        ))));
    }

    let custom_brain = brain_name.is_some() || brain_url.is_some() || input.brain_required.is_some();
    if custom_brain && env_path.is_file() {
        let final_name = brain_name.as_deref().unwrap_or(DEFAULT_BRAIN_NAME);
        let final_url = brain_url.as_deref().unwrap_or(DEFAULT_BRAIN_URL);
        let final_req = input.brain_required.unwrap_or(true);
        rewrite_env_brain(&env_path, final_name, final_url, final_req)?;
    }

    let mut warnings = Vec::new();
    let mut started_server = false;
    let mut started_team = false;

    if input.start_server || input.start_team {
        let herd_bin = repo_dir.join("bin").join("herd");
        if herd_bin.is_file() {
            let mut start_cmd = cmd_with_env(&herd_bin, home, repo_dir);
            start_cmd.args(["-H", &name, "start"]);
            match run_with_timeout(start_cmd, HERD_START_TIMEOUT) {
                Ok((true, o, e)) => {
                    started_server = true;
                    let extra = combine_output(&o, &e);
                    if !extra.is_empty() {
                        log_buf.push('\n');
                        log_buf.push_str(&extra);
                    }
                }
                Ok((false, o, e)) => {
                    let msg = bound_and_redact(&first_error_line(&e, &o, "herd start failed"), &redact_fn);
                    warnings.push(format!("Created ~/herd-{name}, but starting the Herdr server failed: {msg}"));
                }
                Err(e) => {
                    warnings.push(format!("Created ~/herd-{name}, but starting the Herdr server failed: {e}"));
                }
            }
        } else {
            warnings.push(format!("Created ~/herd-{name}, but {} was not found to start it", herd_bin.display()));
        }
    }

    if input.start_team {
        let team_bin = repo_dir.join("bin").join("herd-team");
        if !started_server {
            warnings.push("Skipped starting team because the Herdr server did not start.".to_string());
        } else if team_bin.is_file() {
            let mut team_cmd = cmd_with_env(&team_bin, home, repo_dir);
            team_cmd.args(["-H", &name, "up"]);
            match run_with_timeout(team_cmd, TEAM_UP_TIMEOUT) {
                Ok((true, o, e)) => {
                    started_team = true;
                    let extra = combine_output(&o, &e);
                    if !extra.is_empty() {
                        log_buf.push('\n');
                        log_buf.push_str(&extra);
                    }
                    warnings.push(format!(
                        "Reminder: for a brand-new herd, accept Claude Code's one-time folder trust in ~/herd-{name}/Projects if an agent waits at startup."
                    ));
                }
                Ok((false, o, e)) => {
                    let msg = bound_and_redact(&first_error_line(&e, &o, "herd-team up failed"), &redact_fn);
                    warnings.push(format!("Server started, but launching the agent team failed: {msg}"));
                }
                Err(e) => {
                    warnings.push(format!("Server started, but launching the agent team failed: {e}"));
                }
            }
        } else {
            warnings.push(format!("Server started, but {} was not found", team_bin.display()));
        }
    }

    Ok(CreateLocalHerdResult {
        name: name.clone(),
        session: format!("Herd-{name}"),
        home_dir: home_dir.to_string_lossy().into_owned(),
        env_path: env_path.to_string_lossy().into_owned(),
        sync_note,
        started_server,
        started_team,
        warnings,
        output: bound_and_redact(&log_buf, &redact_fn),
    })
}

pub(super) fn run_herd_action_in(
    home: &Path,
    repo_dir: &Path,
    slug: &str,
    action: LocalHerdAction,
    redact_fn: impl Fn(&str) -> String,
) -> Result<LocalHerdActionResult, AppError> {
    if !valid_herd_slug(slug) {
        return Err(AppError::Invalid("herd name"));
    }
    let env_path = home
        .join(".config")
        .join("herd")
        .join("herds")
        .join(format!("{slug}.env"));
    if !env_path.is_file() {
        return Err(AppError::Invalid("herd is not managed in ~/.config/herd/herds"));
    }

    let (bin_name, subcmd, timeout) = match action {
        LocalHerdAction::Start => ("herd", "start", HERD_START_TIMEOUT),
        LocalHerdAction::Stop => ("herd", "stop", HERD_STOP_TIMEOUT),
        LocalHerdAction::TeamUp => ("herd-team", "up", TEAM_UP_TIMEOUT),
        LocalHerdAction::TeamDown => ("herd-team", "down", TEAM_DOWN_TIMEOUT),
    };

    let bin = repo_dir.join("bin").join(bin_name);
    if !bin.is_file() {
        return Err(AppError::Io(std::io::Error::other(format!(
            "{} not found (configure and sync your fleet-config repo first)",
            bin.display()
        ))));
    }

    let mut cmd = cmd_with_env(&bin, home, repo_dir);
    cmd.args(["-H", slug, subcmd]);
    let (ok, stdout, stderr) = run_with_timeout(cmd, timeout)?;
    let combined = combine_output(&stdout, &stderr);
    let safe = bound_and_redact(&combined, &redact_fn);
    if !ok {
        return Err(AppError::Io(std::io::Error::other(if safe.is_empty() {
            format!("{bin_name} {subcmd} failed")
        } else {
            safe
        })));
    }

    Ok(LocalHerdActionResult {
        name: slug.to_string(),
        action: action.as_str().to_string(),
        output: safe,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[cfg(unix)]
    fn make_executable(p: &Path) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn setup_fake_repo(root: &Path) -> PathBuf {
        let repo = root.join("Github/herd-fleet");
        fs::create_dir_all(repo.join("Teams/roles")).unwrap();
        fs::create_dir_all(repo.join("bin")).unwrap();
        fs::write(
            repo.join("Teams/team.roles"),
            "# name|model|effort|fast|prompt\n\
             Orchestrator|opus|high|fast|roles/orchestrator.md\n\
             Lead-Dev|opus|high|-|roles/lead-dev.md\n\
             Junior-Dev-1|sonnet|medium|-|roles/junior-dev.md\n",
        )
        .unwrap();

        let provision = r#"#!/usr/bin/env bash
set -euo pipefail
name="$1"; shift
roster=""
operator="Test User"
while [ $# -gt 0 ]; do
  case "$1" in
    --roster) roster="$2"; shift 2;;
    --operator) operator="$2"; shift 2;;
    *) shift;;
  esac
done
mkdir -p "$HOME/.config/herd/herds" "$HOME/herd-$name/Teams"
cat > "$HOME/.config/herd/herds/$name.env" <<EOF
HERD_FLEET=$name
HERD_SESSION=Herd-$name
HERD_HOME=$HOME/herd-$name
HERD_OPERATOR="$operator"
BRAIN_NAME=team-brain
BRAIN_URL=https://brain.example.com/mcp
BRAIN_REQUIRED=1
EOF
if [ -n "$roster" ]; then
  cp "$roster" "$HOME/herd-$name/Teams/team.roles"
  printf 'custom-roster=%s\n' "$roster"
else
  cp "$(dirname "$0")/Teams/team.roles" "$HOME/herd-$name/Teams/team.roles"
  printf 'default-roster\n'
fi
"#;
        let p_path = repo.join("provision-local.sh");
        fs::write(&p_path, provision).unwrap();

        let stub_herd = r#"#!/usr/bin/env bash
set -euo pipefail
echo "herd:$*" >> "$HOME/actions.log"
echo "ok $*"
"#;
        let stub_team = r#"#!/usr/bin/env bash
set -euo pipefail
echo "herd-team:$*" >> "$HOME/actions.log"
echo "ok team $*"
"#;
        fs::write(repo.join("bin/herd"), stub_herd).unwrap();
        fs::write(repo.join("bin/herd-team"), stub_team).unwrap();
        #[cfg(unix)]
        {
            make_executable(&p_path);
            make_executable(&repo.join("bin/herd"));
            make_executable(&repo.join("bin/herd-team"));
        }
        repo
    }

    #[test]
    fn slug_and_operator_validation() {
        assert!(valid_herd_slug("review"));
        assert!(valid_herd_slug("team-2"));
        assert!(!valid_herd_slug(""));
        assert!(!valid_herd_slug("-review"));
        assert!(!valid_herd_slug("Review"));
        assert!(!valid_herd_slug("bad_name"));
        assert!(!valid_herd_slug("bad name"));
        assert!(!valid_herd_slug(&"a".repeat(49)));

        assert!(valid_operator("Jane Doe"));
        assert!(valid_operator("O'Brien") == false); // apostrophe rejected for sed/env safety
        assert!(!valid_operator(""));
        assert!(!valid_operator("   "));
        assert!(!valid_operator("a;rm -rf"));
        assert!(!valid_operator("$(whoami)"));
        assert!(!valid_operator("a|b"));
        assert!(!valid_operator(&"x".repeat(81)));
    }

    #[test]
    fn repo_url_validation_and_slug() {
        assert_eq!(
            validate_repo_url("git@github.com:org/fleet.git").unwrap(),
            "git@github.com:org/fleet.git"
        );
        assert_eq!(
            repo_slug_from_url("git@github.com:org/fleet.git"),
            "org/fleet"
        );
        assert_eq!(
            validate_repo_url("https://github.com/org/fleet.git").unwrap(),
            "https://github.com/org/fleet.git"
        );
        assert_eq!(
            repo_slug_from_url("https://github.com/org/fleet.git"),
            "org/fleet"
        );
        assert!(validate_repo_url("http://github.com/org/fleet.git").is_err());
        assert!(validate_repo_url("https://user:pass@github.com/org/fleet.git").is_err());
        assert!(validate_repo_url("git@github.com:../evil.git").is_err());
        assert!(validate_repo_url("-upload-pack=evil").is_err());
        assert!(validate_repo_url("not a url").is_err());
    }

    #[test]
    fn parse_team_roles_reads_real_shape_and_skips_comments() {
        let sample = "# comment\n\nOrchestrator|opus|high|fast|roles/orchestrator.md\nLead-Dev|opus|high|-|roles/lead-dev.md\n";
        let parsed = parse_team_roles(sample);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].0.name, "Orchestrator");
        assert!(parsed[0].0.fast);
        assert_eq!(parsed[0].0.model, "opus");
        assert_eq!(parsed[1].0.name, "Lead-Dev");
        assert!(!parsed[1].0.fast);
        assert_eq!(parsed[1].1, "Lead-Dev|opus|high|-|roles/lead-dev.md");
    }

    #[test]
    fn resolve_repo_dir_respects_symlink_and_guards_override() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();

        // Rejects traversal outside home.
        assert_eq!(resolve_repo_dir(home, Some("../../etc")), home.join("Github/herdr-fleet-local"));
        assert_eq!(resolve_repo_dir(home, Some("/tmp/outside")), home.join("Github/herdr-fleet-local"));

        // Falls back to legacy ~/Github/herd-fleet when only it exists.
        let legacy = home.join("Github/herd-fleet");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join("provision-local.sh"), "#!/bin/sh\n").unwrap();
        assert_eq!(resolve_repo_dir(home, None), legacy);

        // Prefers ~/Github/herdr-fleet-local when both exist.
        let preferred = home.join("Github/herdr-fleet-local");
        fs::create_dir_all(&preferred).unwrap();
        fs::write(preferred.join("provision-local.sh"), "#!/bin/sh\n").unwrap();
        assert_eq!(resolve_repo_dir(home, None), preferred);

        // Accepts valid under-home override.
        assert_eq!(
            resolve_repo_dir(home, Some(&home.join("custom/fleet").to_string_lossy())),
            home.join("custom/fleet")
        );

        // Follows ~/.local/bin/herd symlink when provision-local.sh exists.
        let repo = home.join("src/my-herd-fleet");
        fs::create_dir_all(repo.join("bin")).unwrap();
        fs::write(repo.join("provision-local.sh"), "#!/bin/sh\n").unwrap();
        fs::write(repo.join("bin/herd"), "#!/bin/sh\n").unwrap();
        fs::create_dir_all(home.join(".local/bin")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(repo.join("bin/herd"), home.join(".local/bin/herd")).unwrap();
            assert_eq!(resolve_repo_dir(home, None), repo);
        }
    }

    #[test]
    fn rewrite_env_brain_updates_keys_and_preserves_rest() {
        let tmp = tempfile::tempdir().unwrap();
        let env_path = tmp.path().join("review.env");
        fs::write(
            &env_path,
            "HERD_FLEET=review\nHERD_SESSION=Herd-review\nBRAIN_NAME=team-brain\nBRAIN_URL=https://old/mcp\nBRAIN_REQUIRED=1\n",
        )
        .unwrap();

        rewrite_env_brain(&env_path, "local-brain", "http://127.0.0.1:8080/mcp", false).unwrap();
        let updated = fs::read_to_string(&env_path).unwrap();
        assert!(updated.contains("HERD_FLEET=review"));
        assert!(updated.contains("BRAIN_NAME=local-brain"));
        assert!(updated.contains("BRAIN_URL=http://127.0.0.1:8080/mcp"));
        assert!(updated.contains("BRAIN_REQUIRED=0"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&env_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn create_herd_and_actions_run_cleanly_in_temp_home() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let repo = setup_fake_repo(home);

        // Create herd with subset of roles, custom local brain, and start server.
        let res = create_herd_in(
            home,
            &repo,
            None,
            CreateLocalHerdInput {
                name: "review".into(),
                operator: "Jane Doe".into(),
                roles: Some(vec!["Orchestrator".into(), "Lead-Dev".into()]),
                brain_name: Some("local-brain".into()),
                brain_url: Some("http://127.0.0.1:8080".into()),
                brain_required: Some(false),
                sync_first: false,
                start_server: true,
                start_team: false,
            },
            |s| s.to_string(),
        )
        .unwrap();

        assert_eq!(res.name, "review");
        assert_eq!(res.session, "Herd-review");
        assert!(res.started_server);
        assert!(!res.started_team);
        assert!(res.output.contains("custom-roster="));

        // Roster written to ~/herd-review/Teams/team.roles only has selected roles.
        let roles_written = fs::read_to_string(home.join("herd-review/Teams/team.roles")).unwrap();
        assert!(roles_written.contains("Orchestrator|"));
        assert!(roles_written.contains("Lead-Dev|"));
        assert!(!roles_written.contains("Junior-Dev-1"));

        // Env file updated with normalized /mcp URL and BRAIN_REQUIRED=0.
        let env_text = fs::read_to_string(home.join(".config/herd/herds/review.env")).unwrap();
        assert!(env_text.contains("BRAIN_NAME=local-brain"));
        assert!(env_text.contains("BRAIN_URL=http://127.0.0.1:8080/mcp"));
        assert!(env_text.contains("BRAIN_REQUIRED=0"));

        // Duplicate creation rejected.
        let dup = create_herd_in(
            home,
            &repo,
            None,
            CreateLocalHerdInput {
                name: "review".into(),
                operator: "Jane Doe".into(),
                roles: None,
                brain_name: None,
                brain_url: None,
                brain_required: None,
                sync_first: false,
                start_server: false,
                start_team: false,
            },
            |s| s.to_string(),
        );
        assert!(matches!(dup, Err(AppError::Exists)));

        // Unknown role rejected before provisioning.
        let bad_role = create_herd_in(
            home,
            &repo,
            None,
            CreateLocalHerdInput {
                name: "other".into(),
                operator: "Jane Doe".into(),
                roles: Some(vec!["Nonexistent".into()]),
                brain_name: None,
                brain_url: None,
                brain_required: None,
                sync_first: false,
                start_server: false,
                start_team: false,
            },
            |s| s.to_string(),
        );
        assert!(matches!(bad_role, Err(AppError::Invalid(_))));

        // Managed actions work cleanly.
        run_herd_action_in(home, &repo, "review", LocalHerdAction::TeamUp, |s| s.to_string()).unwrap();
        run_herd_action_in(home, &repo, "review", LocalHerdAction::Stop, |s| s.to_string()).unwrap();
        let actions = fs::read_to_string(home.join("actions.log")).unwrap();
        assert!(actions.contains("herd:-H review start"));
        assert!(actions.contains("herd-team:-H review up"));
        assert!(actions.contains("herd:-H review stop"));
    }

    #[test]
    fn set_herd_brain_switches_managed_unmanaged_and_shadowing_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();

        // 1. Managed herd with a shadowing herd-local brain.env override.
        let m_dir = home.join("herd-managed");
        let cfg_dir = home.join(".config/herd/herds");
        fs::create_dir_all(&m_dir).unwrap();
        fs::create_dir_all(&cfg_dir).unwrap();
        let m_env = cfg_dir.join("managed.env");
        fs::write(&m_env, "HERD_FLEET=managed\nBRAIN_NAME=old\nBRAIN_URL=https://old.example.com/mcp\nBRAIN_REQUIRED=1\n").unwrap();
        let shadow = m_dir.join("brain.env");
        fs::write(&shadow, "BRAIN_URL=http://127.0.0.1:9999/mcp\nOTHER=keep\n").unwrap();

        let res = set_herd_brain_in(home, "managed", "managed", &m_dir, "team-brain", "https://brain.example.com", true).unwrap();
        assert_eq!(res.brain_url, "https://brain.example.com/mcp");
        assert_eq!(PathBuf::from(&res.env_path), m_env);
        assert!(fs::read_to_string(&m_env).unwrap().contains("BRAIN_NAME=team-brain"));
        assert!(fs::read_to_string(&m_env).unwrap().contains("BRAIN_URL=https://brain.example.com/mcp"));
        assert!(fs::read_to_string(&shadow).unwrap().contains("BRAIN_URL=https://brain.example.com/mcp"));
        assert!(fs::read_to_string(&shadow).unwrap().contains("OTHER=keep"));

        // Switch managed herd back to a local loopback brain.
        let res2 = set_herd_brain_in(home, "managed", "managed", &m_dir, "local-dev", "http://127.0.0.1:8080/mcp", false).unwrap();
        assert_eq!(res2.brain_name, "local-dev");
        assert!(fs::read_to_string(&m_env).unwrap().contains("BRAIN_REQUIRED=0"));
        assert!(fs::read_to_string(&m_env).unwrap().contains("BRAIN_URL=http://127.0.0.1:8080/mcp"));

        // 2. Unmanaged local herd creates ~/.herd.env with mode 0600.
        let u_dir = home.join("herd-lab");
        fs::create_dir_all(&u_dir).unwrap();
        let res3 = set_herd_brain_in(home, "lab", "lab", &u_dir, "lab-brain", "http://localhost:1606", false).unwrap();
        assert_eq!(PathBuf::from(&res3.env_path), u_dir.join(".herd.env"));
        let u_text = fs::read_to_string(u_dir.join(".herd.env")).unwrap();
        assert!(u_text.contains("BRAIN_NAME=lab-brain"));
        assert!(u_text.contains("BRAIN_URL=http://localhost:1606/mcp"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(u_dir.join(".herd.env")).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // 3. Rejects invalid brain name and blocked/metadata URLs.
        assert!(set_herd_brain_in(home, "lab", "lab", &u_dir, "-bad", "http://localhost:8080/mcp", false).is_err());
        assert!(set_herd_brain_in(home, "lab", "lab", &u_dir, "ok", "http://169.254.169.254/latest", false).is_err());
        assert!(set_herd_brain_in(home, "lab", "lab", &u_dir, "ok", "ftp://example.com/mcp", false).is_err());
    }

    #[test]
    fn set_herd_inbox_switches_shared_dedicated_named_and_shadowing_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();

        let m_dir = home.join("herd-main");
        let cfg_dir = home.join(".config/herd/herds");
        fs::create_dir_all(&m_dir).unwrap();
        fs::create_dir_all(&cfg_dir).unwrap();
        let m_env = cfg_dir.join("main.env");
        fs::write(&m_env, "HERD_FLEET=main\nHERD_INBOX_ID=shared\nHERD_INBOX_ROOT=\"/old\"\n").unwrap();
        let shadow = m_dir.join("inbox.env");
        fs::write(&shadow, "HERD_INBOX_ID=shared\nKEEP=1\n").unwrap();

        let r1 = set_herd_inbox_in(home, "main", "main", &m_dir, "main", Some("herd")).unwrap();
        assert_eq!(r1.inbox_id, "main");
        assert_eq!(r1.scope, "herd");
        assert!(m_dir.join("state/inbox/boxes").is_dir());
        assert!(fs::read_to_string(&m_env).unwrap().contains("HERD_INBOX_ID=main"));
        assert!(fs::read_to_string(&shadow).unwrap().contains("HERD_INBOX_ID=main"));
        assert!(fs::read_to_string(&shadow).unwrap().contains("KEEP=1"));

        let r2 = set_herd_inbox_in(home, "main", "main", &m_dir, "client-alpha", Some("named")).unwrap();
        assert_eq!(r2.inbox_id, "client-alpha");
        assert_eq!(r2.scope, "named");
        assert!(named_inboxes_dir(home).join("client-alpha/boxes").is_dir());

        let r3 = set_herd_inbox_in(home, "main", "main", &m_dir, "shared", None).unwrap();
        assert_eq!(r3.inbox_id, "shared");
        assert_eq!(r3.scope, "shared");
        assert_eq!(PathBuf::from(&r3.inbox_root), shared_inbox_root(home));

        let u_dir = home.join("herd-flutter");
        fs::create_dir_all(u_dir.join("bin")).unwrap();
        fs::write(u_dir.join("bin/herd-inbox"), "#!/bin/sh\n").unwrap();
        let r4 = set_herd_inbox_in(home, "flutter", "flutter", &u_dir, "client-alpha", None).unwrap();
        assert_eq!(r4.inbox_id, "client-alpha");
        assert_eq!(r4.scope, "named");
        assert!(r4.note.as_deref().unwrap().contains("bin/herd-inbox"));
        assert_eq!(PathBuf::from(&r4.env_path), u_dir.join(".herd.env"));

        assert!(set_herd_inbox_in(home, "flutter", "flutter", &u_dir, "../etc", None).is_err());
        assert!(set_herd_inbox_in(home, "flutter", "flutter", &u_dir, "ok", Some("bogus")).is_err());
    }
}
