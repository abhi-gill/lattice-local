//! Brokered process execution (`plugin_exec`, allow-listed `git`) — the highest-privilege broker,
//! 05-09. It spawns ONLY the system `git` binary, reusing the Phase-4 `stdio_command` discipline
//! (D-07): `env_clear()` + a fixed minimal env (`exec_policy::scrub_env`), vector args (NO shell is
//! ever constructed), and `kill_on_drop(true)` so an orphaned child dies with its supervisor task.
//!
//! Identity is the Rust-minted token (D-05): every op first `authorize`s `Resource::ExecGit`, so an
//! unknown/revoked/ungranted token learns nothing. argv is screened by `exec_policy::screen_argv`
//! (program-executing `-c`/flags + cwd/repo-redirect globals rejected) and the binary is resolved by
//! `exec_policy::resolve_git`; the FIRST use of an explicitly-configured git path requires native
//! confirmation (D-08, 04-24 precedent). The cwd is pinned to the canonicalized vault root.
//!
//! Children are tracked per token in `ChildTracker`; `plugin_deactivate` / an explicit `kill` / app
//! exit all terminate them (`kill_id` / `kill_token` → the supervisor sends SIGKILL; runtime shutdown
//! drops the task → `kill_on_drop`). stdout/stderr stream line-by-line over the `Emit` callback (the
//! command layer forwards them onto a `tauri::ipc::Channel`) under a total per-child output cap.
//!
//! RESIDUAL (D-08, accepted + disclosed): repo-local `.git/config` and hooks can still execute code.
//! The broker cannot prevent that; the consent copy (05-18) discloses it. We do NOT claim to stop it.

use crate::confirm::Confirm;
use crate::grants::{authorize, Resource};
use crate::token::{PluginId, TokenTable};
use crate::PluginError;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;
use tokio::sync::Notify;

/// Hard ceiling on streamed output per child (stdout + stderr combined) — defence against a hostile
/// or runaway git invocation flooding the channel (threat T-05-09-4).
const MAX_OUTPUT: usize = 10 * 1024 * 1024;

/// A streamed exec event. The command layer maps this onto the wire `ExecEvent` it sends over the
/// `tauri::ipc::Channel`; keeping it tauri-free here lets the broker be unit-tested without Tauri.
#[derive(Clone, Debug)]
pub enum ExecEvent {
    Stdout { child: u64, line: String },
    Stderr { child: u64, line: String },
    Exit { child: u64, code: Option<i32> },
}

/// The sink the broker emits streamed events to (the command layer forwards onto a Channel).
pub type Emit = Arc<dyn Fn(ExecEvent) + Send + Sync>;

/// The crate-local mirror of the wire `ExecOp` (`src/commands/plugins.rs`): `tag = "op"`, camelCase.
#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum ExecOp {
    /// Run `program` (must resolve to the allow-listed git) with `args`.
    Spawn { program: String, args: Vec<String> },
    /// Run the default/configured git with `args`.
    Git { args: Vec<String> },
    /// Kill a previously-spawned child owned by this token.
    Kill { child: u64 },
}

/// One live child: who owns it (token + plugin id, for targeted kills) and a kill trigger.
struct Tracked {
    token: String,
    id: PluginId,
    kill: Arc<Notify>,
}

/// Per-token registry of live git children, plus the set of git paths already native-confirmed this
/// session. A child is removed by its own supervisor task when it exits or is killed.
#[derive(Default)]
pub struct ChildTracker {
    inner: Mutex<HashMap<u64, Tracked>>,
    next: AtomicU64,
    confirmed_git: Mutex<HashSet<PathBuf>>,
}

impl ChildTracker {
    pub fn new() -> Self {
        Self::default()
    }

    fn alloc_id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn insert(&self, child: u64, tracked: Tracked) {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).insert(child, tracked);
    }

    fn remove(&self, child: u64) {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).remove(&child);
    }

    /// Kill every child owned by `token` (one plugin instance). Notifies each supervisor; the OS
    /// process is SIGKILLed and the entry removed by the supervisor.
    pub fn kill_token(&self, token: &str) {
        let kills: Vec<Arc<Notify>> = {
            let m = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            m.values().filter(|t| t.token == token).map(|t| t.kill.clone()).collect()
        };
        for k in kills {
            k.notify_one();
        }
    }

    /// Kill every child owned by plugin `id` (the deactivate / kill-switch path — tokens for an id
    /// are revoked together, so children must die together, threat T-05-09-4).
    pub fn kill_id(&self, id: &str) {
        let kills: Vec<Arc<Notify>> = {
            let m = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            m.values().filter(|t| t.id == id).map(|t| t.kill.clone()).collect()
        };
        for k in kills {
            k.notify_one();
        }
    }

    /// Kill a specific child, but ONLY if it belongs to `token` (a plugin cannot kill another's
    /// child). Unknown child or wrong owner => `Denied` (the webview learns nothing).
    fn kill_child_of_token(&self, child: u64, token: &str) -> Result<(), PluginError> {
        let kill = {
            let m = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            match m.get(&child) {
                Some(t) if t.token == token => t.kill.clone(),
                _ => return Err(PluginError::Denied),
            }
        };
        kill.notify_one();
        Ok(())
    }

    fn git_confirmed(&self, path: &Path) -> bool {
        self.confirmed_git.lock().unwrap_or_else(|p| p.into_inner()).contains(path)
    }

    fn confirm_git(&self, path: &Path) {
        self.confirmed_git.lock().unwrap_or_else(|p| p.into_inner()).insert(path.to_path_buf());
    }
}

/// `plugin_exec` broker entry. Returns the child id on spawn, the killed child id on `kill`.
#[allow(clippy::too_many_arguments)]
pub async fn handle(
    table: &TokenTable,
    token: &str,
    op: &Value,
    root: &Path,
    confirm: &dyn Confirm,
    user_git: Option<&str>,
    tracker: Arc<ChildTracker>,
    emit: Emit,
) -> Result<u64, PluginError> {
    // D-05/D-08: identity is the token; `exec.git` must be granted (and was native-confirmed at grant
    // time by 05-06). An unknown/revoked/ungranted token => Denied.
    let id = authorize(table, token, &Resource::ExecGit)?;
    let op: ExecOp = serde_json::from_value(op.clone()).map_err(|_| PluginError::Invalid("op"))?;

    match op {
        ExecOp::Kill { child } => {
            tracker.kill_child_of_token(child, token)?;
            Ok(child)
        }
        ExecOp::Git { args } => {
            spawn_git(&args, user_git, root, confirm, &id, token, tracker, emit).await
        }
        // `spawn` carries an explicit program; it is accepted ONLY if it resolves to the allow-listed
        // git (basename git/git.exe + executable regular file) — so any non-git program is rejected.
        ExecOp::Spawn { program, args } => {
            spawn_git(&args, Some(&program), root, confirm, &id, token, tracker, emit).await
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn spawn_git(
    args: &[String],
    git_override: Option<&str>,
    root: &Path,
    confirm: &dyn Confirm,
    id: &str,
    token: &str,
    tracker: Arc<ChildTracker>,
    emit: Emit,
) -> Result<u64, PluginError> {
    // (1) Screen argv BEFORE anything else (program-executing -c/flags + cwd/repo-redirect globals).
    crate::exec_policy::screen_argv(args)?;

    // (2) Resolve the binary. A user-supplied path is accepted only if it is an executable `git`;
    //     a non-git binary or an absent path degrades to `Invalid("cannot run git")`, never a crash.
    let git = crate::exec_policy::resolve_git(git_override)?;

    // (3) First use of an explicitly-configured git path requires native confirmation (D-08). The
    //     built-in system candidates (git_override == None) are trusted and need no prompt.
    if git_override.is_some() && !tracker.git_confirmed(&git) {
        let ok = confirm.confirm(
            "Run git?",
            &format!(
                "The plugin \"{id}\" will run the git binary at a configured path. Repo-local \
                 .git/config and hooks can still execute code."
            ),
        );
        if !ok {
            return Err(PluginError::Denied);
        }
        tracker.confirm_git(&git);
    }

    // (4) cwd is pinned to the canonicalized vault root (reject a root that cannot be resolved). The
    //     wire op carries no per-call cwd, so there is no caller-supplied path to escape with; the
    //     only escape vectors (`-C`/`--git-dir`/`--work-tree`) were already rejected in step (1).
    let cwd = std::fs::canonicalize(root).map_err(|_| PluginError::Io("cwd".into()))?;

    // (5) Build the child with the Phase-4 stdio_command discipline (D-07): cleared env + fixed
    //     minimal env, vector args (no shell), stdin closed, piped stdout/stderr, kill-on-drop.
    let git_dir = git.parent().unwrap_or_else(|| Path::new(""));
    let mut cmd = Command::new(&git);
    cmd.args(args);
    // NEGATIVE CONTROL (neg_exec_inherit_env, plan 05-21): omit env_clear() so the git child inherits
    // the whole app environment (D-07). run-negative-controls.sh proves this makes
    // `tests/exec.rs::neg_exec_inherit_env_caught_by_env_scrub` FAIL. OFF by default (audit P7).
    #[cfg(not(feature = "neg_exec_inherit_env"))]
    cmd.env_clear();
    #[cfg(feature = "neg_exec_inherit_env")]
    let () = (); // env_clear() deliberately skipped: the app environment leaks into git
    for (k, v) in crate::exec_policy::scrub_env(git_dir) {
        cmd.env(k, v);
    }
    cmd.current_dir(&cwd);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd.kill_on_drop(true);

    let child = cmd.spawn().map_err(|_| PluginError::Invalid("cannot run git"))?;
    Ok(spawn_tracked(tracker, token.to_string(), id.to_string(), child, emit))
}

/// Register `child` under its owner, spawn the stdout/stderr line pumps (output-capped) and a
/// supervisor that emits `Exit` and de-registers on natural exit or kill. Returns the child id.
fn spawn_tracked(
    tracker: Arc<ChildTracker>,
    token: String,
    id: PluginId,
    mut child: tokio::process::Child,
    emit: Emit,
) -> u64 {
    let child_id = tracker.alloc_id();
    let kill = Arc::new(Notify::new());
    let budget = Arc::new(AtomicUsize::new(0));

    if let Some(out) = child.stdout.take() {
        spawn_pump(out, child_id, false, emit.clone(), budget.clone());
    }
    if let Some(err) = child.stderr.take() {
        spawn_pump(err, child_id, true, emit.clone(), budget.clone());
    }

    tracker.insert(child_id, Tracked { token, id, kill: kill.clone() });

    let supervisor_tracker = tracker.clone();
    let supervisor_emit = emit.clone();
    tokio::spawn(async move {
        let code = tokio::select! {
            status = child.wait() => status.ok().and_then(|s| s.code()),
            _ = kill.notified() => {
                let _ = child.start_kill();
                let _ = child.wait().await;
                None
            }
        };
        supervisor_emit(ExecEvent::Exit { child: child_id, code });
        supervisor_tracker.remove(child_id);
    });

    child_id
}

/// Stream a child pipe line-by-line through `emit`, stopping once the shared per-child output budget
/// is exhausted (the remaining output is dropped, the child keeps running to completion).
fn spawn_pump<R>(reader: R, child: u64, is_stderr: bool, emit: Emit, budget: Arc<AtomicUsize>)
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let cost = line.len() + 1;
            if budget.fetch_add(cost, Ordering::SeqCst) + cost > MAX_OUTPUT {
                break;
            }
            let ev = if is_stderr {
                ExecEvent::Stderr { child, line }
            } else {
                ExecEvent::Stdout { child, line }
            };
            emit(ev);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The authoritative kill proof: a genuinely long-running child is terminated by `kill_token`,
    /// and its supervisor de-registers it. Uses a plain `sleep` (not the git-only broker path) so the
    /// kill MECHANISM is exercised deterministically — a git subcommand would exit too fast to prove
    /// the kill rather than a natural exit.
    #[tokio::test]
    async fn child_killed_on_revoke() {
        let tracker = Arc::new(ChildTracker::new());
        let emit: Emit = Arc::new(|_| {});
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        cmd.kill_on_drop(true);
        let child = cmd.spawn().expect("spawn sleep");
        let child_id = spawn_tracked(tracker.clone(), "tok".into(), "p".into(), child, emit);

        // It is tracked and (being a 30s sleep) has not exited on its own.
        assert!(tracker.inner.lock().unwrap().contains_key(&child_id));

        tracker.kill_token("tok");

        // The supervisor must de-register it promptly — proving the process was actually killed
        // (a natural exit of `sleep 30` could not occur within this window).
        for _ in 0..100 {
            if !tracker.inner.lock().unwrap().contains_key(&child_id) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("child was not killed/de-registered by kill_token");
    }
}
