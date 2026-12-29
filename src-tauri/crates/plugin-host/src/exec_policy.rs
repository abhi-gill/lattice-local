//! `git` argv / env screening policy (D-08). This is the reviewable DATA + the pure functions that
//! enforce it; the broker (`exec`) calls these before it ever constructs a `Command`.
//!
//! Three defences, all data-driven so a reviewer can audit the table at a glance:
//!   1. `screen_argv` — reject git's program-executing escape hatches: the `-c <key>=` config keys
//!      that make git run a program (`core.sshCommand`/`fsmonitor`/`editor`/`pager`/`hooksPath`,
//!      `credential.helper`, `alias.*`, `diff.external`, `gpg.program`), the `--upload-pack`/
//!      `--receive-pack`/`--exec`/`-u<program>` flags, and the cwd/repo-redirection globals
//!      (`-C`, `--git-dir`, `--work-tree`, `--exec-path`) that would let git operate outside the vault.
//!   2. `scrub_env` + `is_denied_env_key` — build the child env from a cleared base (fixed PATH +
//!      `GIT_TERMINAL_PROMPT=0`) and name every env key that must NEVER reach git (askpass / ssh /
//!      external-diff / pager / `GIT_*_PROGRAM` / `GIT_CONFIG*` / `LD_*` / `DYLD_*`).
//!   3. `resolve_git` — resolve the binary to an absolute path, accepting a user-supplied path only if
//!      its basename is `git`/`git.exe` and it is an executable regular file; absence degrades to a
//!      clean error (never a crash), which the broker surfaces as a `[plugin/…]` "cannot run git".
//!
//! Every entry below is backed by a rejecting / accepting assertion in `tests/exec.rs`.

use crate::PluginError;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// argv screening
// ---------------------------------------------------------------------------

/// `-c <key>=` config keys whose effect is to make git execute a program. Compared case-insensitively
/// against the key (the part before `=`). `alias.*` and the `credential.<url>.helper` subsection form
/// are handled structurally below (they are families, not single keys).
const DENY_CONFIG_KEYS: &[&str] = &[
    "core.sshcommand",
    "core.fsmonitor",
    "core.editor",
    "core.pager",
    "core.hookspath",
    "credential.helper",
    "diff.external",
    "gpg.program",
];

/// Long flags that name a program for git to run. Rejected bare and in `=value` form.
const DENY_PROGRAM_FLAGS: &[&str] = &["--upload-pack", "--receive-pack", "--exec"];

/// Subcommands where the short `-u` is `--upload-pack` (a program), not `--set-upstream`.
const UPLOAD_PACK_SUBCMDS: &[&str] = &["fetch", "clone", "pull", "ls-remote"];

/// Whether a config `key` (optionally `key=value`) would make git execute a program.
fn is_denied_config(pair: &str) -> bool {
    let key = pair.split('=').next().unwrap_or(pair).trim().to_ascii_lowercase();
    if DENY_CONFIG_KEYS.contains(&key.as_str()) {
        return true;
    }
    // alias.* — every alias can shell out (`!cmd`) or redefine a builtin.
    if key.starts_with("alias.") {
        return true;
    }
    // credential.<url>.helper — the per-URL subsection form of credential.helper.
    if key.starts_with("credential.") && key.ends_with(".helper") {
        return true;
    }
    false
}

/// The first non-option token — the git subcommand. Skips `-c`/`-C` (which consume a following value)
/// and any other `-flag`. Returns `""` if there is no subcommand.
fn subcommand(args: &[String]) -> &str {
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "-c" || a == "-C" {
            i += 2;
            continue;
        }
        if a == "--" {
            return "";
        }
        if a.starts_with('-') {
            i += 1;
            continue;
        }
        return a;
    }
    ""
}

/// Screen a `git` argv vector. `Ok(())` only if no token is a program-executing or cwd-escaping
/// escape hatch. Everything after a `--` separator is treated as operands (pathspecs), never flags.
pub fn screen_argv(args: &[String]) -> Result<(), PluginError> {
    let sub = subcommand(args).to_string();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();

        // Operands after `--` are never flags (so a file literally named `--upload-pack` is fine).
        if a == "--" {
            break;
        }

        // `-c <key>=<val>` (separate) and `-c<key>=<val>` (attached).
        if a == "-c" {
            if let Some(pair) = args.get(i + 1) {
                if is_denied_config(pair) {
                    return Err(PluginError::Denied);
                }
            }
            i += 2;
            continue;
        }
        if let Some(pair) = a.strip_prefix("-c") {
            if !pair.is_empty() {
                if is_denied_config(pair) {
                    return Err(PluginError::Denied);
                }
                i += 1;
                continue;
            }
        }

        // cwd / repo redirection globals — escape the vault working directory.
        if a == "-C" || a.starts_with("-C") && a.len() > 2 {
            return Err(PluginError::Denied);
        }
        for g in ["--git-dir", "--work-tree", "--exec-path"] {
            if a == g || a.starts_with(&format!("{g}=")) {
                return Err(PluginError::Denied);
            }
        }

        // Program-naming long flags.
        for f in DENY_PROGRAM_FLAGS {
            if a == *f || a.starts_with(&format!("{f}=")) {
                return Err(PluginError::Denied);
            }
        }

        // Short `-u`: `--upload-pack` in fetch/clone/pull/ls-remote, else `--set-upstream` (benign).
        if let Some(rest) = a.strip_prefix("-u") {
            if !rest.is_empty() {
                // Attached `-u<program>` only exists as the upload-pack short form → always reject.
                return Err(PluginError::Denied);
            }
            // Bare `-u`: a program only in the upload-pack subcommands.
            if UPLOAD_PACK_SUBCMDS.contains(&sub.as_str()) {
                return Err(PluginError::Denied);
            }
        }

        i += 1;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// environment screening
// ---------------------------------------------------------------------------

#[cfg(unix)]
const FIXED_PATH: &str = "/usr/bin:/bin";
#[cfg(windows)]
const FIXED_PATH: &str = "C:\\Windows\\System32";

#[cfg(unix)]
const PATH_SEP: char = ':';
#[cfg(windows)]
const PATH_SEP: char = ';';

/// Env keys that must NEVER reach git: they name a program for git / the loader to execute, or load
/// code into the process. Exact matches; prefix / `GIT_*_PROGRAM` families are handled structurally.
const DENY_ENV_EXACT: &[&str] = &[
    "GIT_ASKPASS",
    "SSH_ASKPASS",
    "GIT_SSH_COMMAND",
    "GIT_SSH",
    "GIT_EXTERNAL_DIFF",
    "GIT_PAGER",
    "GIT_EDITOR",
];

/// Env key prefixes that must never reach git (`GIT_CONFIG*`, and the dynamic-loader injection vars).
const DENY_ENV_PREFIX: &[&str] = &["GIT_CONFIG", "LD_", "DYLD_"];

/// Whether `key` is an env var the broker must never pass to git (compared case-insensitively).
pub fn is_denied_env_key(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    if DENY_ENV_EXACT.contains(&k.as_str()) {
        return true;
    }
    if DENY_ENV_PREFIX.iter().any(|p| k.starts_with(p)) {
        return true;
    }
    // GIT_*_PROGRAM family (e.g. a future GIT_<X>_PROGRAM that would name an executable).
    k.starts_with("GIT_") && k.ends_with("_PROGRAM")
}

/// The minimal env for the git child, to be applied AFTER `env_clear()` (D-07 stdio_command pattern):
/// a fixed PATH that includes the resolved git's own directory, and `GIT_TERMINAL_PROMPT=0` so git
/// never blocks on an interactive credential prompt. By construction this carries none of the
/// denylisted keys — the askpass / ssh / config-override surface is simply absent.
pub fn scrub_env(git_dir: &Path) -> Vec<(String, String)> {
    let dir = git_dir.to_string_lossy();
    let path = if dir.is_empty() {
        FIXED_PATH.to_string()
    } else {
        format!("{FIXED_PATH}{PATH_SEP}{dir}")
    };
    vec![
        ("PATH".to_string(), path),
        ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()),
    ]
}

// ---------------------------------------------------------------------------
// git binary resolution
// ---------------------------------------------------------------------------

#[cfg(unix)]
const DEFAULT_GIT_CANDIDATES: &[&str] =
    &["/usr/bin/git", "/opt/homebrew/bin/git", "/usr/local/bin/git"];
#[cfg(windows)]
const DEFAULT_GIT_CANDIDATES: &[&str] = &[
    "C:\\Program Files\\Git\\cmd\\git.exe",
    "C:\\Program Files\\Git\\bin\\git.exe",
];

/// Whether `p` is an executable regular file (follows symlinks). On unix checks the mode bits; on
/// windows a readable regular file is treated as executable (no POSIX mode bits).
fn is_executable_file(p: &Path) -> bool {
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

/// Whether the file name of `p` is exactly `git` or `git.exe` (case-insensitive).
fn basename_is_git(p: &Path) -> bool {
    match p.file_name().and_then(|n| n.to_str()) {
        Some(name) => {
            let lower = name.to_ascii_lowercase();
            lower == "git" || lower == "git.exe"
        }
        None => false,
    }
}

/// Resolve the `git` binary (D-08) against the built-in candidate list for this OS.
pub fn resolve_git(user_path: Option<&str>) -> Result<PathBuf, PluginError> {
    resolve_git_from(user_path, DEFAULT_GIT_CANDIDATES)
}

/// Resolve `git` against an explicit candidate list (the production list is injected by `resolve_git`;
/// tests inject a guaranteed-absent list to exercise the clean-degradation path).
///
/// - `Some(path)`: accepted ONLY if its basename is `git`/`git.exe` AND it is an executable regular
///   file — a non-git binary (e.g. `/bin/sh`) or a missing path is rejected.
/// - `None`: the first candidate that is an executable regular file. If none exist, a clean
///   `Invalid("cannot run git")` (no panic) — the broker maps this to a `[plugin/…]` error and
///   obsidian-git shows its own "cannot run git" notice.
pub fn resolve_git_from(user_path: Option<&str>, candidates: &[&str]) -> Result<PathBuf, PluginError> {
    if let Some(p) = user_path {
        let path = PathBuf::from(p);
        if basename_is_git(&path) && is_executable_file(&path) {
            return Ok(path);
        }
        // A user-supplied path that is not an executable `git` is refused, not substituted.
        return Err(PluginError::Invalid("cannot run git"));
    }
    for cand in candidates {
        let path = PathBuf::from(cand);
        if is_executable_file(&path) {
            return Ok(path);
        }
    }
    Err(PluginError::Invalid("cannot run git"))
}
