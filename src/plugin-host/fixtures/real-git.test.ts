// obsidian-git 2.41.1 end-to-end proof (05-16 Task 2, PLGN-05, D-08/D-12/D-13, Pitfall 6).
//
// obsidian-git is the only curated plugin that needs a Node runtime: it `require`s
// `child_process`/`fs`/`fs/promises`/`path`/`os`/`util`/`events` and (on desktop) drives the system
// `git` through simple-git. This suite proves the CLI-backed subset against a REAL temp git repo
// (system git at /usr/bin/git), end-to-end through the node-polyfills -> `plugin_exec` broker path:
//
//   PRONG 1 (deterministic): status -> stage -> commit -> (local bare remote) push -> pull driven
//            directly through the `child_process` polyfill, asserting the real repo state each step.
//   PRONG 2 (the real bundle): the UNMODIFIED 2.41.1 main.js loads, selects its SimpleGit manager
//            because Platform.isDesktopApp=true (`useSimpleGit = Platform.isDesktopApp`), resolves
//            FileSystemAdapter.getBasePath(), reaches `gitReady`, and its gitManager.status() reflects
//            the real repo — simple-git -> child_process polyfill -> plugin_exec -> real git.
//
// HONEST PARTIAL (recorded `partial`, D-08): the askpass credential flow is UNSUPPORTED by design
// (env scrubbed, GIT_TERMINAL_PROMPT=0, no GIT_ASKPASS); Hogan `new Function` diff/hunk templates are
// blocked by the shipping CSP; `window.electron.shell.showItemInFolder` is unsupported (the adapter is
// not a FileSystemAdapter instance). A concurrent running Obsidian with the same auto-backup config
// would double-commit (owner config: auto-backup after file change). These are NOT bugs — they are the
// documented partial reasons for obsidian-git.
//
// The plugin_exec MOCK here runs REAL git in Node (vitest runs in Node), mirroring the Rust broker's
// discipline: env_clear + fixed scrubbed env + GIT_TERMINAL_PROMPT=0, cwd pinned to the repo root,
// output streamed line-by-line (newline-stripped, like BufReader::lines) over the Channel. Fixture is
// gitignored + sha256-pinned (D-12); absent fixture OR absent git => this suite SKIPS cleanly.
import { execFileSync, spawn as nodeSpawn, type ChildProcess, type ChildStream } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { PluginManifest } from "obsidian";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import expectations from "./compat-expectations.json";
import { BufferStore } from "../../app/BufferStore";
import { Workspace } from "../../app/Workspace";
import type { MetadataCache } from "../../model/MetadataCache";
import { Vault } from "../../model/Vault";
import { FakeBackend } from "../../model/testing-backend";
import { installMockIpc, registerMockCommand, sendChannelMessage, endChannel } from "../../testing/mock-ipc";
import type { ExecEvent, ExecOp, FsOp } from "../../ipc/plugins";
import { defineRealFactory, readRealFixture } from "../../testing/plugin-fixture-loader";
import { installPluginBrokerMocks, type BrokerVault } from "../../testing/plugin-broker-mock";
import { createChildProcess } from "../node-polyfills/child-process";
import { makePreflight, type StatData } from "../node-polyfills/index";
import { loadBuffer } from "../node-polyfills/process-buffer";
import { CURATED_API_VERSION, curatedById } from "../manifest/curated";
import { buildActivation } from "../bootstrap";

const GIT_ID = "obsidian-git";
const GIT_BIN = "/usr/bin/git";
const delay = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));
const flush = async (): Promise<void> => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};
async function waitFor(pred: () => boolean, ms = 10000): Promise<boolean> {
  const t0 = Date.now();
  while (Date.now() - t0 < ms) {
    if (pred()) return true;
    await delay(25);
  }
  return pred();
}

const gitAvailable = (() => {
  try {
    execFileSync(GIT_BIN, ["--version"], { stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
})();

// ─── a plugin_exec mock that runs REAL git, mirroring the Rust broker (05-09) ───────────────────────

interface ExecRecord {
  /** Every git spawn seen: program, argv and the (scrubbed) env the child actually got. */
  spawns: Array<{ program: string; args: string[]; env: Record<string, string> }>;
}

/** Scrubbed env mirroring exec_policy::scrub_env: fixed PATH, GIT_TERMINAL_PROMPT=0, NO askpass. */
function scrubbedEnv(repoRoot: string): Record<string, string> {
  return {
    PATH: "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin",
    HOME: repoRoot,
    GIT_TERMINAL_PROMPT: "0",
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: "/dev/null",
    LANG: "C",
  };
}

/** Register the plugin_exec broker mock: spawns real git at `repoRoot`, streams output line-by-line. */
function installRealGitExec(repoRoot: string): ExecRecord {
  const record: ExecRecord = { spawns: [] };
  const children = new Map<number, ChildProcess>();
  let nextId = 0;

  registerMockCommand("plugin_exec", (args) => {
    const op = args.op as ExecOp;
    const channel = args.onEvent;
    if (op.op === "kill") {
      children.get(op.child)?.kill("SIGKILL");
      return op.child;
    }
    const program = op.op === "spawn" ? op.program : "git";
    const argv = op.args;
    const env = scrubbedEnv(repoRoot);
    record.spawns.push({ program, args: argv, env });

    const id = ++nextId;
    const child = nodeSpawn(GIT_BIN, argv, { cwd: repoRoot, env });
    children.set(id, child);

    // Stream line-by-line (newline-stripped), mirroring the Rust BufReader::lines() pump.
    const pump = (kind: "stdout" | "stderr", stream: ChildStream): void => {
      let buf = "";
      stream.on("data", (chunk) => {
        buf += chunk.toString("utf8");
        let nl = buf.indexOf("\n");
        while (nl >= 0) {
          sendChannelMessage(channel, { kind, child: id, line: buf.slice(0, nl) } satisfies ExecEvent);
          buf = buf.slice(nl + 1);
          nl = buf.indexOf("\n");
        }
      });
      stream.on("end", () => {
        if (buf.length > 0) sendChannelMessage(channel, { kind, child: id, line: buf } satisfies ExecEvent);
      });
    };
    if (child.stdout) pump("stdout", child.stdout);
    if (child.stderr) pump("stderr", child.stderr);

    child.on("close", (code) => {
      sendChannelMessage(channel, { kind: "exit", child: id, code } satisfies ExecEvent);
      endChannel(channel);
      children.delete(id);
    });
    child.on("error", () => {
      sendChannelMessage(channel, { kind: "exit", child: id, code: 1 } satisfies ExecEvent);
      endChannel(channel);
      children.delete(id);
    });
    return id;
  });
  return record;
}

/** A BrokerVault (plugin_fs backing) over the REAL temp repo filesystem so fs + exec see one repo. */
function realBrokerVault(root: string): BrokerVault {
  const abs = (p: string): string => join(root, p.replace(/^\/+/, ""));
  return {
    has: (p) => existsSync(abs(p)),
    read: (p) => readFileSync(abs(p), "utf8"),
    put: (p, c) => writeFileSync(abs(p), c),
    remove: (p) => rmSync(abs(p), { recursive: true, force: true }),
    rename: (from, to) => renameSync(abs(from), abs(to)),
  };
}

/** Preflight snapshot (Pitfall 6): the vault base dir, its `.git`, and the git binary. */
function buildPreflight(root: string): Map<string, StatData> {
  const statOf = (p: string): StatData => {
    const s = statSync(p);
    return { isFile: s.isFile(), isDirectory: s.isDirectory(), size: s.size, mtimeMs: s.mtimeMs };
  };
  return makePreflight({
    [root]: statOf(root),
    [join(root, ".git")]: statOf(join(root, ".git")),
    [GIT_BIN]: statOf(GIT_BIN),
  });
}

/** Drive one git command through the child_process polyfill (-> plugin_exec -> real git). */
function runGit(cp: { spawn(c: string, a?: string[]): { stdout: { on(e: string, cb: (c: unknown) => void): void }; stderr: { on(e: string, cb: (c: unknown) => void): void }; on(e: string, cb: (code: number | null) => void): void } }, argv: string[]): Promise<{ code: number | null; stdout: string; stderr: string }> {
  return new Promise((resolve) => {
    const child = cp.spawn("git", argv) as unknown as {
      stdout: { on(e: string, cb: (c: unknown) => void): void };
      stderr: { on(e: string, cb: (c: unknown) => void): void };
      on(e: string, cb: (code: number | null) => void): void;
    };
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (c) => (stdout += String(c)));
    child.stderr.on("data", (c) => (stderr += String(c)));
    child.on("close", (code) => resolve({ code, stdout, stderr }));
  });
}

// ─── cheap always-run invariant (no fixture/git needed): the committed expectation is `partial`. ────
describe("obsidian-git compat expectation", () => {
  it("is recorded `partial` against its D-12 sha256 at API 1.14.4 with documented reasons", () => {
    const e = (expectations as Record<string, { status?: string; sha256?: string; api?: string; proven?: unknown; reasons?: string[] }>)[GIT_ID];
    expect(e?.status).toBe("partial");
    expect(e?.sha256).toBe(curatedById(GIT_ID)?.sha256);
    expect(e?.api).toBe(CURATED_API_VERSION);
    expect(e?.proven).toBe("05-16");
    // The honest partial reasons must be recorded (askpass, Hogan diff, showItemInFolder).
    const reasons = (e?.reasons ?? []).join(" | ").toLowerCase();
    expect(reasons).toContain("askpass");
    expect(reasons).toContain("new function");
    expect(reasons).toContain("showitemin");
  });
});

const fixture = readRealFixture(GIT_ID);
if (!fixture.present || !gitAvailable) {
  // Write the skip notice SYNCHRONOUSLY to stderr rather than via console.warn. A top-level
  // console.* in a file whose suite is then entirely skipped emits an `onUserConsoleLog` RPC that
  // can still be in flight when the vitest worker tears down, surfacing intermittently as
  // `EnvironmentTeardownError: Closing rpc while "onUserConsoleLog" was pending` (0 tests fail — a
  // console-near-teardown race). process.stderr.write does not go through that RPC channel, so the
  // suite stays DETERMINISTIC for the 05-22 gate while the message (and every git assertion) is kept.
  const stderr = (globalThis as { process?: { stderr?: { write(s: string): void } } }).process?.stderr;
  stderr?.write(
    `[real-git] SKIP: ${!gitAvailable ? "system git not found at /usr/bin/git" : `${GIT_ID} fixture absent`}.\n` +
      `  Fetch the fixture with: node scripts/fetch-plugin-fixtures.mjs --from-vault ~/Obsidian/hireEz-vault/.obsidian/plugins\n`,
  );
}

const run = fixture.present && gitAvailable ? describe : describe.skip;

run("real obsidian-git end-to-end (2.41.1, system git, exec broker)", () => {
  let repo: string;
  let remote: string;

  beforeAll(() => {
    repo = mkdtempSync(join(tmpdir(), "lattice-git-repo-"));
    remote = mkdtempSync(join(tmpdir(), "lattice-git-remote-"));
    const git = (cwd: string, ...a: string[]): void => void execFileSync(GIT_BIN, a, { cwd, stdio: "ignore" });
    // A real repo with a committed file + an author, and a local BARE remote (no credentials needed).
    git(repo, "init", "-b", "main");
    git(repo, "config", "user.name", "Lattice Test");
    git(repo, "config", "user.email", "test@lattice.local");
    git(repo, "config", "commit.gpgsign", "false");
    writeFileSync(join(repo, "README.md"), "# Vault\n");
    git(repo, "add", "README.md");
    git(repo, "commit", "-m", "initial");
    execFileSync(GIT_BIN, ["init", "--bare", "-b", "main"], { cwd: remote, stdio: "ignore" });
    git(repo, "remote", "add", "origin", remote);
    git(repo, "push", "-u", "origin", "main");
  });

  afterAll(() => {
    if (repo) rmSync(repo, { recursive: true, force: true });
    if (remote) rmSync(remote, { recursive: true, force: true });
  });

  it("re-hashes to the pinned D-12 sha256 (the only artifact that loads)", () => {
    expect(fixture.sha256).toBe(curatedById(GIT_ID)?.sha256);
  });

  // ─── PRONG 1: the CLI-backed subset, driven deterministically through plugin_exec ────────────────
  it("drives status -> stage -> commit -> push -> pull against the real temp repo via plugin_exec", async () => {
    installMockIpc();
    const record = installRealGitExec(repo);
    await loadBuffer();
    const cp = createChildProcess({ token: "tok-git", execGranted: true }) as {
      spawn(c: string, a?: string[]): { stdout: { on(e: string, cb: (c: unknown) => void): void }; stderr: { on(e: string, cb: (c: unknown) => void): void }; on(e: string, cb: (code: number | null) => void): void };
    };

    // git --version (what obsidian-git's isGitInstalled() runs) works through the broker.
    const version = await runGit(cp, ["--version"]);
    expect(version.code).toBe(0);
    expect(version.stdout).toMatch(/git version 2\./);

    // STATUS: a fresh working change is reported.
    writeFileSync(join(repo, "note.md"), "hello\n");
    const status1 = await runGit(cp, ["status", "--porcelain=v1"]);
    expect(status1.code).toBe(0);
    expect(status1.stdout).toContain("?? note.md");

    // STAGE:
    const add = await runGit(cp, ["add", "--", "note.md"]);
    expect(add.code).toBe(0);
    const status2 = await runGit(cp, ["status", "--porcelain=v1"]);
    expect(status2.stdout).toContain("A  note.md");

    // COMMIT:
    const commit = await runGit(cp, ["commit", "-m", "add note via broker"]);
    expect(commit.code).toBe(0);
    const log = await runGit(cp, ["log", "--oneline", "-1"]);
    expect(log.stdout).toContain("add note via broker");

    // PUSH to the local bare remote (no credentials — askpass not needed):
    const push = await runGit(cp, ["push", "origin", "main"]);
    expect(push.code).toBe(0);
    // The bare remote now points at our new commit.
    const remoteHead = execFileSync(GIT_BIN, ["rev-parse", "main"], { cwd: remote }).toString().trim();
    const localHead = execFileSync(GIT_BIN, ["rev-parse", "HEAD"], { cwd: repo }).toString().trim();
    expect(remoteHead).toBe(localHead);

    // PULL is up-to-date (round-trips the same broker path):
    const pull = await runGit(cp, ["pull", "origin", "main"]);
    expect(pull.code).toBe(0);
    expect(`${pull.stdout}${pull.stderr}`.toLowerCase()).toMatch(/up to date|already up/);

    // Every spawn went through the broker with the scrubbed env — NO askpass, GIT_TERMINAL_PROMPT=0.
    expect(record.spawns.length).toBeGreaterThanOrEqual(6);
    for (const s of record.spawns) {
      expect(s.program).toBe("git");
      expect(s.env.GIT_TERMINAL_PROMPT).toBe("0");
      expect(s.env.GIT_ASKPASS).toBeUndefined();
      expect(s.env.SSH_ASKPASS).toBeUndefined();
    }
  });

  // ─── PRONG 2: the UNMODIFIED bundle loads, selects SimpleGit, and status reflects the real repo ──
  async function activateGit() {
    installMockIpc();
    const record = installRealGitExec(repo);
    const brokers = installPluginBrokerMocks({ vault: realBrokerVault(repo), basePath: repo, initialData: {} });

    const backend = new FakeBackend({ "README.md": "# Vault\n" });
    const vault = new Vault(backend);
    await vault.load();
    const buffers = new BufferStore(vault, () => []);
    const ws = new Workspace(vault, buffers);

    const m = fixture.manifest ?? {};
    const manifest = {
      id: GIT_ID,
      name: String(m.name ?? "Git"),
      version: String(m.version ?? "2.41.1"),
      minAppVersion: String(m.minAppVersion ?? "1.13.0"),
      author: String(m.author ?? "Vinzent"),
      description: String(m.description ?? ""),
    } as PluginManifest;

    defineRealFactory(GIT_ID, fixture.mainBytes!);
    const activation = await buildActivation({
      id: GIT_ID,
      manifest,
      ws,
      vault,
      metadataCache: {} as MetadataCache,
      token: brokers.token,
      basePath: repo,
      nodePolyfills: {
        token: brokers.token,
        basePath: repo,
        grants: { allow: ["fs.vault", "fs.adapter", "exec.git"], deny: [] },
        preflight: buildPreflight(repo),
        platform: "darwin",
      },
    });
    ws.setLayoutReady();
    await flush();
    return { ...activation, record };
  }

  it("loads, selects SimpleGit (Platform.isDesktopApp=true), and reaches gitReady on the real repo", async () => {
    const { result } = await activateGit();
    const dispose = result.dispose;
    try {
      expect(result.status).toBe("loaded");
      const plugin = result.plugin as unknown as {
        useSimpleGit: boolean;
        gitManager?: { git?: unknown; status?: (o?: unknown) => Promise<unknown> };
        gitReady?: boolean;
      };
      // useSimpleGit === Platform.isDesktopApp === true (D-13) -> the SimpleGit manager is chosen.
      expect(plugin.useSimpleGit).toBe(true);
      // init() runs on layout-ready; setGitInstance() assigns `.git` after isGitInstalled() resolves.
      const ready = await waitFor(() => !!plugin.gitManager?.git);
      expect(ready).toBe(true);
      expect(plugin.gitManager!.git).toBeDefined();
      expect(typeof plugin.gitManager!.status).toBe("function");
      // checkRequirements() against a REAL repo resolves "valid" -> gitReady.
      await waitFor(() => plugin.gitReady === true);
      expect(plugin.gitReady).toBe(true);
    } finally {
      dispose();
    }
  });

  it("gitManager.status() reflects the real repo via simple-git -> child_process -> plugin_exec", async () => {
    const { result, record } = await activateGit();
    const dispose = result.dispose;
    try {
      const plugin = result.plugin as unknown as { gitManager?: { git?: unknown; status(): Promise<{ staged?: unknown[]; changed?: unknown[]; all?: unknown[] }> } };
      await waitFor(() => !!plugin.gitManager?.git);
      writeFileSync(join(repo, "wip.md"), "work in progress\n");
      const status = await plugin.gitManager!.status();
      // The real `git status` (through the broker) surfaced our untracked change.
      const files = JSON.stringify(status);
      expect(files).toContain("wip.md");
      // The bundle really spawned git through the broker (not a stub).
      expect(record.spawns.some((s) => s.program === "git")).toBe(true);
      rmSync(join(repo, "wip.md"), { force: true });
    } finally {
      dispose();
    }
  });

  // ─── honest partial reasons, proven (not just documented) ────────────────────────────────────────
  it("askpass is unsupported: spawned git env is scrubbed (GIT_TERMINAL_PROMPT=0, no GIT_ASKPASS) and no askpass script is written", async () => {
    const { result, record } = await activateGit();
    const dispose = result.dispose;
    try {
      expect(record.spawns.length).toBeGreaterThan(0);
      for (const s of record.spawns) {
        expect(s.env.GIT_TERMINAL_PROMPT).toBe("0");
        expect("GIT_ASKPASS" in s.env).toBe(false);
      }
      // obsidian-git's askpass flow writes `obsidian_askpass.sh`; it must never have run.
      expect(existsSync(join(repo, "obsidian_askpass.sh"))).toBe(false);
    } finally {
      dispose();
    }
  });

  it("showItemInFolder is unsupported: the vault adapter is not a FileSystemAdapter instance", async () => {
    const { app, result } = await activateGit();
    const dispose = result.dispose;
    try {
      const ob = (await import("../obsidian-shim/index")).obsidianModule(GIT_ID) as Record<string, unknown>;
      const FileSystemAdapter = ob.FileSystemAdapter as new () => unknown;
      const adapter = (app as unknown as { vault: { adapter: unknown } }).vault.adapter;
      // The instanceof guard obsidian-git uses for its "Show in system explorer" menu item is FALSE,
      // so that electron-only (window.electron.shell.showItemInFolder) path is never taken.
      expect(adapter instanceof FileSystemAdapter).toBe(false);
    } finally {
      dispose();
    }
  });

  it("htmlToMarkdown is loud-unsupported (the HTML->MD + Hogan `new Function` diff features cannot run)", async () => {
    const ob = (await import("../obsidian-shim/index")).obsidianModule(GIT_ID) as { htmlToMarkdown: (h: string) => string };
    expect(() => ob.htmlToMarkdown("<b>x</b>")).toThrow(/not supported/i);
  });
});
