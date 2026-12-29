// Node-builtin polyfills unit suite (05-16 Task 1, PLGN-05, D-05/D-07/D-08, Pitfall 6).
//
// Proves the four invariants the plan names: (1) a GRANT-LESS token is refused by fs + exec; (2)
// `path`/`os`/`util`/`events` are pure (no IPC, no grant); (3) sync `statSync`/`existsSync` are served
// from the preflight snapshot while every OTHER sync `fs` call throws naming itself (Pitfall 6); (4)
// `spawn` is git-only (non-git throws), streams over the exec broker, and the lazy `Buffer` works.
import type { ExecEvent, ExecOp, FsOp } from "../../ipc/plugins";
import { afterEach, describe, expect, it } from "vitest";
import { installMockIpc, registerMockCommand, sendChannelMessage, endChannel } from "../../testing/mock-ipc";
import { UnsupportedApiError } from "../obsidian-shim/unsupported";
import { buildNodePolyfills, makePreflight, type NodePolyfillContext } from "./index";
import { EventEmitter } from "./util-events";
import { isBufferLoaded, loadBuffer } from "./process-buffer";

const PID = "obsidian-git";
const GRANTED = { allow: ["fs.vault", "fs.adapter", "exec.git"], deny: [] };
const NONE = { allow: [], deny: [] };

function polys(over: Partial<NodePolyfillContext> = {}): (id: string, pluginId: string) => unknown {
  return buildNodePolyfills({
    token: "tok-1",
    basePath: "/mock/vault",
    grants: over.grants ?? GRANTED,
    preflight: over.preflight,
    platform: over.platform ?? "darwin",
    ...over,
  });
}

/** Install a plugin_fs mock over a tiny in-memory store; record the ops it receives. */
function mockFs(seed: Record<string, string> = {}): { ops: FsOp[] } {
  const files = new Map(Object.entries(seed));
  const ops: FsOp[] = [];
  registerMockCommand("plugin_fs", (args) => {
    const op = args.op as FsOp;
    ops.push(op);
    switch (op.op) {
      case "read":
        if (!files.has(op.path)) throw `[plugin/not_found] ${op.path}`;
        return { contents: files.get(op.path) };
      case "write":
        files.set(op.path, op.contents);
        return {};
      case "exists":
        return { exists: files.has(op.path) };
      case "list":
        return { entries: [...files.keys()] };
      default:
        return {};
    }
  });
  return { ops };
}

afterEach(() => {
  // Each test re-installs the transport + its own command mocks.
});

describe("node-polyfills: pure path/os/util/events (no IPC, no grant)", () => {
  it("path is pure and POSIX-correct for join/resolve/basename/dirname/relative", () => {
    const p = polys({ grants: NONE }) ("path", PID) as {
      join(...a: string[]): string;
      resolve(...a: string[]): string;
      basename(p: string, e?: string): string;
      dirname(p: string): string;
      relative(a: string, b: string): string;
      sep: string;
    };
    expect(p.join("a", "b", "../c")).toBe("a/c");
    expect(p.resolve("/vault", "notes", "x.md")).toBe("/vault/notes/x.md");
    expect(p.basename("/vault/notes/x.md")).toBe("x.md");
    expect(p.basename("/vault/notes/x.md", ".md")).toBe("x");
    expect(p.dirname("/vault/notes/x.md")).toBe("/vault/notes");
    expect(p.relative("/vault/a", "/vault/b/c")).toBe("../b/c");
    expect(p.sep).toBe("/");
  });

  it("os reports the activation platform + inert constants", () => {
    const osMod = polys({ grants: NONE, platform: "darwin" })("os", PID) as {
      platform(): string;
      homedir(): string;
      tmpdir(): string;
      EOL: string;
    };
    expect(osMod.platform()).toBe("darwin");
    expect(osMod.EOL).toBe("\n");
    expect(typeof osMod.homedir()).toBe("string");
    expect(typeof osMod.tmpdir()).toBe("string");
  });

  it("util.isDeepStrictEqual + events.EventEmitter work (simple-git's event substrate)", () => {
    const util = polys({ grants: NONE })("util", PID) as { isDeepStrictEqual(a: unknown, b: unknown): boolean };
    expect(util.isDeepStrictEqual({ a: [1, 2] }, { a: [1, 2] })).toBe(true);
    expect(util.isDeepStrictEqual({ a: 1 }, { a: 2 })).toBe(false);

    const Events = polys({ grants: NONE })("events", PID) as typeof EventEmitter;
    expect(Events.EventEmitter).toBe(Events);
    const ee = new Events();
    let got: unknown;
    ee.on("x", (v) => (got = v));
    ee.emit("x", 42);
    expect(got).toBe(42);
  });

  it("require('path') twice returns the SAME memoised handle", () => {
    const np = polys({ grants: NONE });
    expect(np("path", PID)).toBe(np("path", PID));
  });
});

describe("node-polyfills: fs sync is confined to the preflight snapshot (Pitfall 6)", () => {
  it("statSync_from_snapshot: statSync/existsSync answer from the snapshot, lstatSync too", () => {
    const preflight = makePreflight({
      "/mock/vault": { isFile: false, isDirectory: true, size: 0, mtimeMs: 1 },
      "/usr/bin/git": { isFile: true, isDirectory: false, size: 100, mtimeMs: 2 },
    });
    const fs = polys({ preflight })("fs", PID) as {
      statSync(p: string): { isDirectory(): boolean; isFile(): boolean };
      lstatSync(p: string): { isDirectory(): boolean };
      existsSync(p: string): boolean;
    };
    expect(fs.statSync("/mock/vault").isDirectory()).toBe(true);
    expect(fs.statSync("/usr/bin/git").isFile()).toBe(true);
    expect(fs.lstatSync("/mock/vault").isDirectory()).toBe(true);
    expect(fs.existsSync("/mock/vault")).toBe(true);
    expect(fs.existsSync("/nope")).toBe(false);
    // statSync of an unknown path throws an ENOENT-shaped error (file-exists catches it => "false").
    expect(() => fs.statSync("/nope")).toThrow(/ENOENT/);
  });

  it("readFileSync_throws_unsupported: every non-snapshot sync fs call throws naming itself", () => {
    const fs = polys()("fs", PID) as Record<string, (...a: unknown[]) => unknown>;
    for (const member of ["readFileSync", "writeFileSync", "mkdirSync", "readdirSync", "rmSync"]) {
      expect(() => fs[member]!("x")).toThrow(UnsupportedApiError);
      expect(() => fs[member]!("x")).toThrow(new RegExp(`fs\\.${member}`));
    }
  });
});

describe("node-polyfills: fs/promises is brokered + grant-checked", () => {
  it("granted readFile/writeFile route through plugin_fs with the token", async () => {
    installMockIpc();
    const { ops } = mockFs({ ".git/config": "[core]\n" });
    const fsp = polys()("fs/promises", PID) as {
      readFile(p: string, o?: string): Promise<string>;
      writeFile(p: string, d: string): Promise<void>;
    };
    expect(await fsp.readFile(".git/config", "utf8")).toBe("[core]\n");
    await fsp.writeFile("out.txt", "hi");
    expect(ops.some((o) => o.op === "read" && o.path === ".git/config")).toBe(true);
    expect(ops.some((o) => o.op === "write" && o.path === "out.txt")).toBe(true);
  });

  it("grantless_token_denied: fs/promises refuses early (loud) when the plugin has no fs grant", async () => {
    installMockIpc();
    mockFs();
    const fsp = polys({ grants: NONE })("fs/promises", PID) as { readFile(p: string): Promise<string> };
    await expect(fsp.readFile("x")).rejects.toBeInstanceOf(UnsupportedApiError);
  });

  it("stat/appendFile have no broker backing and throw loudly (never a silent wrong shape)", () => {
    const fsp = polys()("fs/promises", PID) as Record<string, (...a: unknown[]) => unknown>;
    expect(() => fsp.stat!("x")).toThrow(UnsupportedApiError);
    expect(() => fsp.appendFile!("x", "y")).toThrow(/fs\/promises\.appendFile/);
  });
});

describe("node-polyfills: child_process is git-only over plugin_exec (T-05-16-1)", () => {
  it("spawn_non_git_throws: spawning any non-git program is refused", () => {
    const cp = polys()("child_process", PID) as { spawn(c: string, a?: string[]): unknown };
    expect(() => cp.spawn("rm", ["-rf", "/"])).toThrow(UnsupportedApiError);
    expect(() => cp.spawn("/bin/sh", ["-c", "echo hi"])).toThrow(/git/);
  });

  it("grantless_token_denied: spawn('git') refuses early without the exec.git grant", () => {
    const cp = polys({ grants: NONE })("child_process", PID) as { spawn(c: string, a?: string[]): unknown };
    expect(() => cp.spawn("git", ["status"])).toThrow(UnsupportedApiError);
  });

  it("exec/execSync/spawnSync/fork are loud-unsupported", () => {
    const cp = polys()("child_process", PID) as Record<string, (...a: unknown[]) => unknown>;
    for (const m of ["exec", "execSync", "execFile", "spawnSync", "fork"]) {
      expect(() => cp[m]!("git")).toThrow(UnsupportedApiError);
    }
  });

  it("granted spawn('git') streams stdout as Buffer chunks and fires exit+close with the code", async () => {
    installMockIpc();
    let channelArg: unknown;
    registerMockCommand("plugin_exec", (args) => {
      const op = args.op as ExecOp;
      channelArg = args.onEvent;
      if (op.op === "spawn") {
        // Stream two stdout lines then exit 0 — the broker contract (newline-stripped lines).
        queueMicrotask(() => {
          sendChannelMessage(channelArg, { kind: "stdout", child: 1, line: "## main" } satisfies ExecEvent);
          sendChannelMessage(channelArg, { kind: "stdout", child: 1, line: "?? new.md" } satisfies ExecEvent);
          sendChannelMessage(channelArg, { kind: "exit", child: 1, code: 0 } satisfies ExecEvent);
          endChannel(channelArg);
        });
        return 1;
      }
      return 1;
    });

    const cp = polys()("child_process", PID) as { spawn(c: string, a?: string[]): EventEmitter & { stdout: EventEmitter } };
    await loadBuffer();
    const child = cp.spawn("git", ["status", "--porcelain=v1", "-b"]);

    const out = await new Promise<{ code: number | null; text: string }>((resolve) => {
      let text = "";
      child.stdout.on("data", (chunk) => (text += String(chunk)));
      child.on("close", (code) => resolve({ code: code as number | null, text }));
    });
    // Newlines were re-added so a line-based parser sees delimited output (broker strips them).
    expect(out.text).toContain("## main\n");
    expect(out.text).toContain("?? new.md\n");
    expect(out.code).toBe(0);
  });

  it("Buffer (lazy buffer package) concat + toString('utf8') work", async () => {
    const B = await loadBuffer();
    expect(isBufferLoaded()).toBe(true);
    const joined = B.concat([B.from("café ", "utf8"), B.from("漢字", "utf8")]);
    expect(joined.toString("utf8")).toBe("café 漢字");
  });
});
