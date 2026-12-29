// `child_process` polyfill — git spawn bridged to the `plugin_exec` broker (05-16, D-08, T-05-16-1).
//
// This is the ONLY way plugin code reaches a process, and it reaches EXACTLY ONE: the system `git`.
// `spawn('git', args, {cwd})` returns a Node-`ChildProcess`-shaped object whose stdout/stderr are fed
// by the `plugin_exec` Channel (line-by-line, newline re-added so simple-git's parsers see delimited
// output), whose `exit`/`close` fire with the real git exit code, and whose `kill()` routes to the
// broker's `kill` op. Any NON-git program (`rm`, `sh`, `node`, …) throws `UnsupportedApiError`
// (T-05-16-1 — only git is brokered); `exec`/`execFile`/`spawnSync`/`fork` are loud-unsupported too.
//
// Identity is the Rust-minted TOKEN (D-05); Rust re-screens argv/env, scrubs `GIT_ASKPASS` etc. and
// forces `GIT_TERMINAL_PROMPT=0` (D-08). The caller's `options.cwd`/`options.env` are IGNORED here —
// the broker pins cwd to the vault root and supplies a fixed scrubbed env. The TS side refuses early
// when the plugin has no `exec.git` grant.

import { pluginExec, type ExecEvent } from "../../ipc/plugins";
import { UnsupportedApiError } from "../obsidian-shim/unsupported";
import { EventEmitter } from "./util-events";
import { bufferSync } from "./process-buffer";

export interface ChildProcessConfig {
  /** Rust-minted per-activation token — the only identity the broker trusts (D-05). */
  token: string;
  /** True when the plugin holds the `exec.git` grant; else every spawn refuses. */
  execGranted: boolean;
}

/** basename of a command, tolerating both `/` and `\` separators (a configured git path may be absolute). */
function baseName(command: string): string {
  const i = Math.max(command.lastIndexOf("/"), command.lastIndexOf("\\"));
  return i < 0 ? command : command.slice(i + 1);
}

function isGit(command: string): boolean {
  const b = baseName(command).toLowerCase();
  return b === "git" || b === "git.exe";
}

/** A Node-`ChildProcess`-shaped bridge over one `plugin_exec` invocation. */
class BrokeredGitProcess extends EventEmitter {
  readonly stdout = new EventEmitter();
  readonly stderr = new EventEmitter();
  /** Broker spawns git with stdin closed (`Stdio::null()`), so there is no writable stdin (honest). */
  readonly stdin = null;
  killed = false;
  pid: number | undefined;

  private readonly tok: string;
  private childId: number | undefined;
  private pendingKill: string | number | undefined;
  private exited = false;

  constructor(token: string, program: string, args: string[]) {
    super();
    this.tok = token;
    const B = bufferSync();
    const toChunk = (line: string): unknown => (B ? B.from(line + "\n", "utf8") : line + "\n");

    const onEvent = (event: ExecEvent): void => {
      switch (event.kind) {
        case "stdout":
          this.stdout.emit("data", toChunk(event.line));
          break;
        case "stderr":
          this.stderr.emit("data", toChunk(event.line));
          break;
        case "exit":
          this.finish(event.code);
          break;
      }
    };

    pluginExec(token, { op: "spawn", program, args }, onEvent)
      .then((id) => {
        this.childId = id;
        this.pid = id;
        this.emit("spawn");
        // A kill requested before the id resolved is applied now.
        if (this.pendingKill !== undefined) this.kill(this.pendingKill);
      })
      .catch((err: unknown) => {
        // A spawn failure (e.g. git not installed) surfaces as a Node 'error' event — obsidian-git's
        // own "Cannot run git command" handling catches this, so it degrades, never crashes (D-08).
        const e = err instanceof Error ? err : new Error(String(err));
        this.stdout.emit("end");
        this.stderr.emit("end");
        this.emit("error", e);
      });
  }

  private finish(code: number | null): void {
    if (this.exited) return;
    this.exited = true;
    this.stdout.emit("end");
    this.stderr.emit("end");
    // simple-git listens to BOTH 'exit' and 'close'; obsidian-git's spawn helper listens to 'close'.
    this.emit("exit", code, null);
    this.emit("close", code, null);
  }

  kill(signal?: string | number): boolean {
    this.killed = true;
    if (this.childId === undefined) {
      this.pendingKill = signal ?? "SIGTERM";
      return true;
    }
    // Fire-and-forget the broker kill; the resulting exit event drives finish().
    void pluginExec(this.tok, { op: "kill", child: this.childId }, () => {}).catch(() => {});
    return true;
  }
}

export function createChildProcess(cfg: ChildProcessConfig): Record<string, unknown> {
  const spawn = (command: string, args: readonly string[] = [], _options?: unknown): BrokeredGitProcess => {
    void _options; // cwd/env are pinned+scrubbed by the Rust broker (D-08); a caller cannot override.
    if (typeof command !== "string" || !isGit(command)) {
      throw new UnsupportedApiError(
        "child_process.spawn",
        `child_process.spawn is brokered to the system 'git' only (T-05-16-1); refusing to spawn ` +
          `'${String(command)}'. No other program can be launched from a plugin.`,
      );
    }
    if (!cfg.execGranted) {
      throw new UnsupportedApiError(
        "child_process.spawn",
        `child_process.spawn('git') refused: this plugin has no exec.git grant. Grant git execution ` +
          `(native confirmation, D-08) to enable it. The Rust broker re-checks regardless.`,
      );
    }
    return new BrokeredGitProcess(cfg.token, command, [...args]);
  };

  const unsupported = (member: string) => (): never => {
    throw new UnsupportedApiError(
      `child_process.${member}`,
      `child_process.${member} is not supported — only the streaming, grant-checked spawn('git', …) ` +
        `is brokered (D-08). Use spawn with the git binary.`,
    );
  };

  const mod: Record<string, unknown> = {
    spawn,
    exec: unsupported("exec"),
    execSync: unsupported("execSync"),
    execFile: unsupported("execFile"),
    execFileSync: unsupported("execFileSync"),
    spawnSync: unsupported("spawnSync"),
    fork: unsupported("fork"),
  };
  mod.default = mod;
  return mod;
}
