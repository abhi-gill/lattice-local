//! Integration tests for the `plugin_exec` broker (05-09): the `exec_policy` argv/`-c`/env denylist
//! table (Task 1) and the git exec broker — spawn / screen / stream / track / kill (Task 2).
//!
//! The denylist tests are a reviewable TABLE: every forbidden flag / config key has its own rejecting
//! assertion, and the benign baseline (`status`, `commit`, `-c user.name=`) is asserted to pass. The
//! broker tests run against a throwaway temp git repo and are skipped with a clear message only if no
//! `git` binary is present (git 2.50.1 is present on the dev machine, so they all run).

use plugin_host::confirm::AutoConfirm;
use plugin_host::exec::{ChildTracker, Emit, ExecEvent};
use plugin_host::exec_policy::{is_denied_env_key, resolve_git, resolve_git_from, screen_argv, scrub_env};
use plugin_host::grants::{GrantRule, Grants};
use plugin_host::token::{Activation, TokenTable};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

// ---------------------------------------------------------------------------
// Task 2 — git exec broker: spawn, screen, stream, track, kill
// ---------------------------------------------------------------------------

type Events = Arc<Mutex<Vec<ExecEvent>>>;

/// A token in `table` granted `exec.git`, plus the raw token string.
fn granted() -> (TokenTable, String) {
    let table = TokenTable::new();
    let grants = Grants { allow: vec![GrantRule::ExecGit], deny: vec![] };
    let tok = table
        .mint(Activation { id: "obsidian-git".into(), grants, base_path: "/tmp".into() })
        .into_string();
    (table, tok)
}

/// An `Emit` that appends every event to a shared vector for assertions.
fn collector() -> (Events, Emit) {
    let ev: Events = Arc::new(Mutex::new(Vec::new()));
    let sink = ev.clone();
    let emit: Emit = Arc::new(move |e| sink.lock().unwrap().push(e));
    (ev, emit)
}

/// Poll the collected events for the `Exit` of `child` (up to ~10s), returning its exit code.
async fn wait_exit(ev: &Events, child: u64) -> Option<i32> {
    for _ in 0..200 {
        let found = ev.lock().unwrap().iter().find_map(|e| match e {
            ExecEvent::Exit { child: c, code } if *c == child => Some(*code),
            _ => None,
        });
        if let Some(code) = found {
            return code;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no Exit event for child {child}");
}

/// Collected stdout lines.
fn stdout_lines(ev: &Events) -> Vec<String> {
    ev.lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            ExecEvent::Stdout { line, .. } => Some(line.clone()),
            _ => None,
        })
        .collect()
}

/// A throwaway git repo with one untracked file. `None` if `git` is unavailable (test skips).
fn init_repo() -> Option<tempfile::TempDir> {
    if resolve_git(None).is_err() {
        eprintln!("skipping: no git binary present");
        return None;
    }
    let d = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(d.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap()
    };
    git(&["init", "-q"]);
    std::fs::write(d.path().join("a.txt"), "hi").unwrap();
    Some(d)
}

fn git_op(args: &[&str]) -> serde_json::Value {
    serde_json::json!({ "op": "git", "args": args })
}

/// `git status --porcelain` streams a stdout line for the untracked file and exits 0.
#[tokio::test]
async fn status_streams_output() {
    let Some(repo) = init_repo() else { return };
    let (table, tok) = granted();
    let (ev, emit) = collector();
    let tracker = Arc::new(ChildTracker::new());
    let child = plugin_host::exec::handle(
        &table,
        &tok,
        &git_op(&["status", "--porcelain"]),
        repo.path(),
        &AutoConfirm(true),
        None,
        tracker,
        emit,
    )
    .await
    .expect("git status spawns");
    let code = wait_exit(&ev, child).await;
    assert_eq!(code, Some(0), "clean git status exits 0");
    assert!(
        stdout_lines(&ev).iter().any(|l| l.contains("a.txt")),
        "the untracked file is streamed over the channel"
    );
}

/// A program-executing `-c` config key is rejected before any spawn.
#[tokio::test]
async fn argv_escape_rejected() {
    let (table, tok) = granted();
    let (_ev, emit) = collector();
    let tracker = Arc::new(ChildTracker::new());
    let err = plugin_host::exec::handle(
        &table,
        &tok,
        &git_op(&["-c", "core.sshCommand=/bin/sh", "status"]),
        Path::new("/tmp"),
        &AutoConfirm(true),
        None,
        tracker,
        emit,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, plugin_host::PluginError::Denied));
}

/// A cwd/repo-redirect flag (`-C <path>`) is rejected before any spawn.
#[tokio::test]
async fn cwd_escape_rejected() {
    let (table, tok) = granted();
    let (_ev, emit) = collector();
    let tracker = Arc::new(ChildTracker::new());
    let err = plugin_host::exec::handle(
        &table,
        &tok,
        &git_op(&["-C", "/etc", "status"]),
        Path::new("/tmp"),
        &AutoConfirm(true),
        None,
        tracker,
        emit,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, plugin_host::PluginError::Denied));
}

/// `exec.spawn` of a non-git binary (`/bin/sh`) is refused — the broker runs git and nothing else.
#[tokio::test]
async fn non_git_binary_rejected() {
    let (table, tok) = granted();
    let (_ev, emit) = collector();
    let tracker = Arc::new(ChildTracker::new());
    let op = serde_json::json!({ "op": "spawn", "program": "/bin/sh", "args": ["-c", "echo hi"] });
    let err = plugin_host::exec::handle(
        &table,
        &tok,
        &op,
        Path::new("/tmp"),
        &AutoConfirm(true),
        None,
        tracker,
        emit,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, plugin_host::PluginError::Invalid(_)));
}

/// A missing git path degrades to a clean error (not a crash): `exec.spawn` of a non-existent git.
#[tokio::test]
async fn missing_git_degrades() {
    let (table, tok) = granted();
    let (_ev, emit) = collector();
    let tracker = Arc::new(ChildTracker::new());
    let op = serde_json::json!({ "op": "spawn", "program": "/nonexistent/bin/git", "args": [] });
    let err = plugin_host::exec::handle(
        &table,
        &tok,
        &op,
        Path::new("/tmp"),
        &AutoConfirm(true),
        None,
        tracker,
        emit,
    )
    .await
    .unwrap_err();
    assert!(format!("{err}").contains("cannot run git"));
}

/// An unknown token, and a known token WITHOUT the `exec.git` grant, are both denied.
#[tokio::test]
async fn ungranted_token_denied() {
    let (_ev, emit) = collector();
    let tracker = Arc::new(ChildTracker::new());

    // Unknown token.
    let table = TokenTable::new();
    let err = plugin_host::exec::handle(
        &table,
        "deadbeef",
        &git_op(&["status"]),
        Path::new("/tmp"),
        &AutoConfirm(true),
        None,
        tracker.clone(),
        emit.clone(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, plugin_host::PluginError::Denied));

    // Known token but no exec.git grant.
    let table = TokenTable::new();
    let tok = table
        .mint(Activation { id: "x".into(), grants: Grants::default(), base_path: "/tmp".into() })
        .into_string();
    let err = plugin_host::exec::handle(
        &table,
        &tok,
        &git_op(&["status"]),
        Path::new("/tmp"),
        &AutoConfirm(true),
        None,
        tracker,
        emit,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, plugin_host::PluginError::Denied));
}

/// A user-supplied git path requires native confirmation on first use: a rejecting confirmer denies,
/// an accepting confirmer runs it. (Default system git needs no confirmation — covered elsewhere.)
#[tokio::test]
async fn user_git_path_requires_native_confirmation() {
    let Some(repo) = init_repo() else { return };
    let system_git = resolve_git(None).unwrap();
    // Copy the system git to a temp path whose basename is still `git`.
    let bindir = tempfile::tempdir().unwrap();
    let user_git = bindir.path().join("git");
    std::fs::copy(&system_git, &user_git).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&user_git, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let user_git = user_git.to_string_lossy().into_owned();

    // Rejecting confirmer => Denied, nothing spawned.
    let (table, tok) = granted();
    let (_ev, emit) = collector();
    let tracker = Arc::new(ChildTracker::new());
    let err = plugin_host::exec::handle(
        &table,
        &tok,
        &git_op(&["status"]),
        repo.path(),
        &AutoConfirm(false),
        Some(&user_git),
        tracker,
        emit,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, plugin_host::PluginError::Denied), "a declined confirmation denies");

    // Accepting confirmer => the confirmed user git path is spawned and supervised to completion.
    // (We don't assert an exit CODE: the copied binary may be an environment-sensitive shim; the
    // point is that confirmation ALLOWED the spawn and the supervisor streamed it to an Exit event.)
    let (ev, emit) = collector();
    let tracker = Arc::new(ChildTracker::new());
    let child = plugin_host::exec::handle(
        &table,
        &tok,
        &git_op(&["status", "--porcelain"]),
        repo.path(),
        &AutoConfirm(true),
        Some(&user_git),
        tracker,
        emit,
    )
    .await
    .expect("confirmed user git runs");
    assert!(child > 0, "a confirmed user git path is spawned");
    let _ = wait_exit(&ev, child).await;
}

/// The spawned git child must NOT inherit the app environment (D-07 env_clear). This backs the 05-21
/// negative control `neg_exec_inherit_env`: we poison the PARENT process env with a git-config
/// injection (GIT_CONFIG_COUNT/KEY/VALUE, git's highest-precedence config source), run `git config
/// --get user.name` through the broker, and assert the injected value never surfaces. env_clear()
/// strips it in the shipped code; the `neg_exec_inherit_env` mutation (which omits env_clear) lets it
/// leak and makes THIS test FAIL — proving the env scrub is real.
#[tokio::test]
async fn neg_exec_inherit_env_caught_by_env_scrub() {
    let Some(repo) = init_repo() else { return };
    std::env::set_var("GIT_CONFIG_COUNT", "1");
    std::env::set_var("GIT_CONFIG_KEY_0", "user.name");
    std::env::set_var("GIT_CONFIG_VALUE_0", "LEAKED_FROM_PARENT_ENV");
    let (table, tok) = granted();
    let (ev, emit) = collector();
    let tracker = Arc::new(ChildTracker::new());
    let child = plugin_host::exec::handle(
        &table,
        &tok,
        &git_op(&["config", "--get", "user.name"]),
        repo.path(),
        &AutoConfirm(true),
        None,
        tracker,
        emit,
    )
    .await
    .expect("git config spawns");
    let _ = wait_exit(&ev, child).await;
    let out = stdout_lines(&ev).join("\n");
    // Clean up the process env promptly (minimise the window for parallel tests).
    std::env::remove_var("GIT_CONFIG_COUNT");
    std::env::remove_var("GIT_CONFIG_KEY_0");
    std::env::remove_var("GIT_CONFIG_VALUE_0");
    assert!(
        !out.contains("LEAKED_FROM_PARENT_ENV"),
        "env_clear() must strip the app environment from the git child (got: {out:?})"
    );
}

// ---------------------------------------------------------------------------
// Task 1 — exec_policy denylist table (argv / -c / env)
// ---------------------------------------------------------------------------

/// Every program-executing `-c <key>=` config key is rejected — one row per key (D-08).
#[test]
fn config_denylist_table_rejects_every_program_executing_key() {
    let denied_keys = [
        "core.sshCommand",
        "core.fsmonitor",
        "core.editor",
        "core.pager",
        "core.hooksPath",
        "credential.helper",
        "diff.external",
        "gpg.program",
        "alias.co",            // alias.* (any alias runs a program)
        "alias.whatever",
        "CORE.EDITOR",         // keys are case-insensitive
        "credential.https://example.com.helper", // subsection form of credential.*.helper
    ];
    for key in denied_keys {
        // separate form:  git -c <key>=<val> status
        assert!(
            screen_argv(&argv(&["-c", &format!("{key}=/bin/sh"), "status"])).is_err(),
            "separate -c {key}= must be rejected"
        );
        // attached form:  git -c<key>=<val> status
        assert!(
            screen_argv(&argv(&[&format!("-c{key}=/bin/sh"), "status"])).is_err(),
            "attached -c{key}= must be rejected"
        );
        // bare-key boolean form:  git -c <key> status
        assert!(
            screen_argv(&argv(&["-c", key, "status"])).is_err(),
            "bare -c {key} must be rejected"
        );
    }
}

/// A benign `-c user.name=` / `-c user.email=` is allowed (obsidian-git sets identity this way).
#[test]
fn benign_config_keys_pass() {
    assert!(screen_argv(&argv(&["-c", "user.name=Ada", "-c", "user.email=a@b.c", "commit"])).is_ok());
    assert!(screen_argv(&argv(&["-c", "core.autocrlf=false", "status"])).is_ok());
}

/// Program-executing flags are rejected — one row per flag (D-08).
#[test]
fn flag_denylist_table_rejects_program_executing_flags() {
    // --upload-pack / --receive-pack / --exec, bare and =value forms.
    assert!(screen_argv(&argv(&["fetch", "--upload-pack", "/bin/sh"])).is_err());
    assert!(screen_argv(&argv(&["fetch", "--upload-pack=/bin/sh"])).is_err());
    assert!(screen_argv(&argv(&["push", "--receive-pack", "/bin/sh"])).is_err());
    assert!(screen_argv(&argv(&["push", "--receive-pack=/bin/sh"])).is_err());
    assert!(screen_argv(&argv(&["push", "--exec=/bin/sh"])).is_err());
    assert!(screen_argv(&argv(&["submodule", "--exec"])).is_err());
    // -u<program> short upload-pack, attached form is always rejected.
    assert!(screen_argv(&argv(&["fetch", "-u/bin/sh"])).is_err());
    // bare -u in an upload-pack subcommand (fetch/clone/pull/ls-remote) is the short upload-pack.
    assert!(screen_argv(&argv(&["fetch", "-u", "/bin/sh"])).is_err());
    assert!(screen_argv(&argv(&["clone", "-u", "/bin/sh", "git://x/y"])).is_err());
}

/// Bare `-u` in `git push` is `--set-upstream` (benign) and must NOT be rejected.
#[test]
fn push_set_upstream_u_is_allowed() {
    assert!(screen_argv(&argv(&["push", "-u", "origin", "main"])).is_ok());
}

/// Directory / repo-redirection globals escape the vault cwd and are rejected (cwd-escape guard).
#[test]
fn cwd_and_repo_redirect_flags_rejected() {
    assert!(screen_argv(&argv(&["-C", "/etc", "status"])).is_err(), "-C <path> escapes the vault");
    assert!(screen_argv(&argv(&["-C/etc", "status"])).is_err());
    assert!(screen_argv(&argv(&["--git-dir=/etc", "status"])).is_err());
    assert!(screen_argv(&argv(&["--git-dir", "/etc", "status"])).is_err());
    assert!(screen_argv(&argv(&["--work-tree=/etc", "status"])).is_err());
    assert!(screen_argv(&argv(&["--exec-path=/tmp/evil", "status"])).is_err());
}

/// Benign everyday obsidian-git invocations pass screening.
#[test]
fn benign_everyday_invocations_pass() {
    assert!(screen_argv(&argv(&["status", "--porcelain"])).is_ok());
    assert!(screen_argv(&argv(&["add", "-A"])).is_ok());
    assert!(screen_argv(&argv(&["commit", "-m", "msg"])).is_ok());
    assert!(screen_argv(&argv(&["pull", "--no-edit"])).is_ok());
    assert!(screen_argv(&argv(&["push"])).is_ok());
    assert!(screen_argv(&argv(&[])).is_ok());
    // Pathspecs after `--` are operands, never screened as flags.
    assert!(screen_argv(&argv(&["add", "--", "--upload-pack"])).is_ok());
}

/// The env denylist is a table: every forbidden key is recognised by `is_denied_env_key`.
#[test]
fn env_denylist_table_recognises_every_forbidden_key() {
    let denied = [
        "GIT_ASKPASS",
        "SSH_ASKPASS",
        "GIT_SSH_COMMAND",
        "GIT_SSH",
        "GIT_EXTERNAL_DIFF",
        "GIT_PAGER",
        "GIT_EDITOR",
        "GIT_SEQUENCE_EDITOR_PROGRAM", // GIT_*_PROGRAM family
        "GIT_CONFIG",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_COUNT",
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "DYLD_INSERT_LIBRARIES",
        "dyld_insert_libraries", // case-insensitive
    ];
    for k in denied {
        assert!(is_denied_env_key(k), "{k} must be on the env denylist");
    }
    // Benign keys are not denied.
    assert!(!is_denied_env_key("PATH"));
    assert!(!is_denied_env_key("GIT_TERMINAL_PROMPT"));
}

/// `scrub_env` starts from a cleared env: fixed PATH (incl. the resolved git dir), terminal prompt
/// forced off, and NONE of the denylisted keys present.
#[test]
fn scrub_env_is_minimal_and_carries_no_denylisted_key() {
    let env = scrub_env(Path::new("/usr/bin"));
    let path = env.iter().find(|(k, _)| k == "PATH").expect("PATH set");
    assert!(path.1.contains("/usr/bin"), "PATH includes the resolved git dir");
    assert!(env.iter().any(|(k, v)| k == "GIT_TERMINAL_PROMPT" && v == "0"));
    for (k, _) in &env {
        assert!(!is_denied_env_key(k), "scrubbed env must never carry a denylisted key: {k}");
    }
}

/// `resolve_git(None)` picks an existing system candidate (git is present here).
#[test]
fn resolve_git_default_finds_system_git() {
    let git = resolve_git(None).expect("a system git must resolve on this machine");
    assert_eq!(git.file_name().unwrap().to_string_lossy(), "git");
    assert!(git.is_file());
}

/// With no existing candidate, resolution degrades to a clean error (no crash) — the `CannotRunGit`
/// path. Uses an injected candidate list that is guaranteed absent.
#[test]
fn resolve_git_absent_degrades_cleanly() {
    let err = resolve_git_from(None, &["/nonexistent/also-git", "/does/not/exist/git"]).unwrap_err();
    assert!(format!("{err}").contains("cannot run git"), "clean degradation, not a crash");
}

/// A user-supplied path is accepted only if its basename is `git`/`git.exe` and it is an executable
/// regular file; a non-git binary is rejected (so `exec.spawn` of `/bin/sh` cannot pass).
#[test]
fn resolve_git_rejects_non_git_binary() {
    // /bin/sh exists and is executable but its basename is not git.
    assert!(resolve_git(Some("/bin/sh")).is_err(), "non-git basename must be rejected");
    // A path that does not exist is rejected.
    assert!(resolve_git(Some("/nonexistent/git")).is_err());
    // The real system git, supplied explicitly, is accepted.
    if Path::new("/usr/bin/git").exists() {
        assert!(resolve_git(Some("/usr/bin/git")).is_ok());
    }
}
