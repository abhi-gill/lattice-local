// `fs` polyfill — the SYNC surface, confined to a preflight snapshot (05-16, Pitfall 6, D-07).
//
// THE PROBLEM (Pitfall 6): the plugin↔Rust bridge is async-only (IPC), so a REAL synchronous `fs`
// cannot exist. But simple-git's bundled `@kwsites/file-exists` calls `fs.statSync(baseDir)` at
// startup and REFUSES to run if it throws — so a tiny set of sync answers must be pre-computed.
//
// THE FIX: `plugin_activate` returns (and the host augments with one `plugin_fs` stat) a PREFLIGHT
// SNAPSHOT — the stat of the vault base dir, the resolved `git` path and the plugin's own dir. The
// snapshot backs `statSync`/`existsSync`/`lstatSync` for exactly those paths. EVERY OTHER sync `fs`
// call (`readFileSync`/`writeFileSync`/`mkdirSync`/…) throws `UnsupportedApiError` NAMING the call —
// never a silent wrong answer (Pitfall 3 / D-01). Async I/O lives in `fs/promises` (over `plugin_fs`).

import { UnsupportedApiError } from "../obsidian-shim/unsupported";
import type { StatData } from "./index";
import { statFrom } from "./index";

export interface FsSyncConfig {
  /** Absolute-path → stat snapshot built at activation (vault base, git path, plugin dir). */
  preflight: Map<string, StatData>;
  /** The `fs.promises` object (async, brokered) exposed as `fs.promises` for completeness. */
  promises: Record<string, unknown>;
}

/** Normalise an absolute path for snapshot lookup (collapse `//`, drop a trailing slash). */
function keyOf(path: string): string {
  const p = String(path).replace(/\/{2,}/g, "/");
  return p.length > 1 && p.endsWith("/") ? p.slice(0, -1) : p;
}

export function createFs(cfg: FsSyncConfig): Record<string, unknown> {
  const lookup = (path: unknown): StatData | undefined => cfg.preflight.get(keyOf(String(path)));

  const statSync = (path: unknown, opts?: { throwIfNoEntry?: boolean }): unknown => {
    const data = lookup(path);
    if (data) return statFrom(data);
    // Match Node: `throwIfNoEntry:false` yields `undefined`; otherwise an ENOENT-shaped throw that
    // `@kwsites/file-exists` catches and treats as "does not exist".
    if (opts && opts.throwIfNoEntry === false) return undefined;
    const err = new Error(`ENOENT: no such file or directory, stat '${String(path)}'`) as Error & { code?: string };
    err.code = "ENOENT";
    throw err;
  };

  const existsSync = (path: unknown): boolean => lookup(path) !== undefined;

  // Known sync members: statSync/lstatSync/existsSync (snapshot-backed). Everything else is a loud,
  // named throw. A Proxy makes "every OTHER sync call throws naming the call" exhaustive — a plugin
  // reaching for `readFileSync`/`writeFileSync`/`readdirSync`/… gets a precise UnsupportedApiError.
  const known: Record<string, unknown> = {
    statSync,
    lstatSync: statSync,
    existsSync,
    promises: cfg.promises,
    constants: { F_OK: 0, R_OK: 4, W_OK: 2, X_OK: 1 },
    // `realpathSync` is sync path resolution with no I/O need — answer from the snapshot's identity.
    realpathSync: Object.assign((path: unknown): string => String(path), {
      native: (path: unknown): string => String(path),
    }),
  };

  return new Proxy(known, {
    get(target, prop, receiver) {
      if (typeof prop !== "string") return Reflect.get(target, prop, receiver);
      if (prop in target) return Reflect.get(target, prop, receiver);
      if (prop === "default") return receiver;
      // Any other member — sync method, async-callback method, stream — is not provided. Return a
      // function that throws when CALLED and names the exact member (feature-detection stays quiet).
      return (..._args: unknown[]): never => {
        void _args;
        throw new UnsupportedApiError(
          `fs.${prop}`,
          `fs.${prop} is not available in the Lattice plugin host (webview IPC is async-only; only ` +
            `statSync/existsSync are served from the activation preflight snapshot — Pitfall 6). Use fs/promises.`,
        );
      };
    },
    has(target, prop) {
      return Reflect.has(target, prop);
    },
  });
}
