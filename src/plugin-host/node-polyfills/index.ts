// Node-builtin polyfills bridged to the Rust brokers (05-16, Pattern 2, D-05/D-07/D-08).
//
// This is the live implementation behind the require-shim's `nodePolyfill(id, pluginId)` seam
// (05-10 left it a loud stub). For one activation it returns, per builtin id:
//   - `path` / `os` / `util` / `events` : PURE JS — no IPC, no grant (path math, OS constants, util
//     helpers, EventEmitter). simple-git's child/stream events extend `events.EventEmitter`.
//   - `fs`                               : SYNC surface confined to the preflight snapshot (Pitfall 6);
//                                          every other sync call throws naming itself.
//   - `fs/promises`                      : async I/O over `plugin_fs`, token-bound + grant-checked.
//   - `child_process`                    : git-only `spawn` over `plugin_exec`, token-bound + exec-grant.
//
// Identity is the Rust-minted TOKEN (D-05); Rust re-checks every effect. The TS side refuses early
// (deny>allow) so an ungranted plugin gets a clear message, not a broker round-trip. `Buffer`/`process`
// are injected as wrapper PARAMETERS (process-buffer.ts), not as builtins and never as globals.

import type { Grants } from "../../ipc/plugins";
import { createChildProcess } from "./child-process";
import { createFs } from "./fs";
import { createFsPromises } from "./fs-promises";
import { createOs } from "./os";
import { createPath } from "./path";
import { createEvents, createUtil } from "./util-events";

/** Node-style platform string (D-13). The plugin-host zone has no `@types/node`, so this is local. */
export type NodePlatform = "darwin" | "win32" | "linux";

/** A stat snapshot entry (the fields `@kwsites/file-exists`/simple-git read at startup). */
export interface StatData {
  isFile: boolean;
  isDirectory: boolean;
  isSymbolicLink?: boolean;
  size?: number;
  mtimeMs?: number;
}

/** Build a Node `Stats`-shaped object (methods + fields) from snapshot data. */
export function statFrom(data: StatData): Record<string, unknown> {
  return {
    isFile: () => data.isFile,
    isDirectory: () => data.isDirectory,
    isSymbolicLink: () => data.isSymbolicLink ?? false,
    isBlockDevice: () => false,
    isCharacterDevice: () => false,
    isFIFO: () => false,
    isSocket: () => false,
    size: data.size ?? 0,
    mtimeMs: data.mtimeMs ?? 0,
    ctimeMs: data.mtimeMs ?? 0,
    mtime: new Date(data.mtimeMs ?? 0),
    ctime: new Date(data.mtimeMs ?? 0),
    mode: data.isDirectory ? 0o40755 : 0o100644,
  };
}

/** Build the absolute-path → StatData preflight snapshot from a plain record (host + tests). */
export function makePreflight(entries: Record<string, StatData>): Map<string, StatData> {
  const map = new Map<string, StatData>();
  for (const [path, data] of Object.entries(entries)) {
    const p = path.replace(/\/{2,}/g, "/");
    map.set(p.length > 1 && p.endsWith("/") ? p.slice(0, -1) : p, data);
  }
  return map;
}

/** Everything the brokered polyfills need from an activation. */
export interface NodePolyfillContext {
  /** Rust-minted per-activation token (D-05); authenticates every brokered fs/exec effect. */
  token: string;
  /** Absolute vault base path from `plugin_activate` — `process.cwd()` + preflight root. */
  basePath: string;
  /** The plugin's evaluated grants (deny>allow). Empty grants => fs/exec refuse early. */
  grants: Grants;
  /** Absolute-path → stat snapshot that backs sync `statSync`/`existsSync` (Pitfall 6). */
  preflight?: Map<string, StatData>;
  /** Node-style platform for `os`/`process` (D-13: darwin/win32/linux). Defaults to darwin. */
  platform?: NodePlatform;
  /** Scrubbed env for `process.env` (defaults to empty — no host env leaks, T-05-16-2). */
  env?: Record<string, string>;
}

/** deny beats allow; unknown resource denies (D-05). */
function isGranted(grants: Grants, resource: string): boolean {
  if (grants.deny.includes(resource)) return false;
  return grants.allow.includes(resource);
}

/** The plugin may do filesystem effects when it holds a vault OR adapter fs grant. */
function fsGranted(grants: Grants): boolean {
  return isGranted(grants, "fs.vault") || isGranted(grants, "fs.adapter");
}

/**
 * Build the per-activation `nodePolyfill(id, pluginId)` dispatcher. Each builtin id resolves to a
 * memoised module object (so repeated `require('path')` returns the same handle). `pluginId` is
 * accepted for parity with the seam signature but identity is the token, never the id (D-05).
 */
export function buildNodePolyfills(ctx: NodePolyfillContext): (id: string, pluginId: string) => unknown {
  const cache = new Map<string, unknown>();
  const platform: NodePlatform = ctx.platform ?? "darwin";
  const preflight = ctx.preflight ?? new Map<string, StatData>();

  // `fs.promises` must be the SAME object `require('fs/promises')` returns (identity), so memoise it.
  const getFsPromises = (): Record<string, unknown> => {
    let p = cache.get("fs/promises") as Record<string, unknown> | undefined;
    if (!p) {
      p = createFsPromises({ token: ctx.token, fsGranted: fsGranted(ctx.grants) }) as Record<string, unknown>;
      cache.set("fs/promises", p);
    }
    return p;
  };

  const build = (id: string): unknown => {
    switch (id) {
      case "path":
        return createPath();
      case "os":
        return createOs({ platform });
      case "util":
        return createUtil();
      case "events":
        return createEvents();
      case "fs/promises":
        return getFsPromises();
      case "fs":
        return createFs({ preflight, promises: getFsPromises() });
      case "child_process":
        return createChildProcess({ token: ctx.token, execGranted: isGranted(ctx.grants, "exec.git") });
      default:
        throw new Error(`Node builtin '${id}' is not polyfilled by Lattice.`);
    }
  };

  return (id: string): unknown => {
    let handle = cache.get(id);
    if (handle === undefined) {
      handle = build(id);
      cache.set(id, handle);
    }
    return handle;
  };
}
