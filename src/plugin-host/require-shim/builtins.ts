// Node-builtin dispatch for the require shim (Pattern 2, D-07).
//
// Plugins that assume a Node runtime `require('fs')`/`require('child_process')` etc. Those
// effects must be brokered through Rust (grant-checked, token-bound) — the real polyfills land
// in 05-16. Until then this dispatch keeps the SEAM in place: a stable per-id handle that FAILS
// LOUDLY on any access (never a silent `undefined`), plus the grant-check hook the broker plans
// will fill. A loud stub is deliberately chosen over a half-working one so missing Node support
// is obvious during bring-up rather than silently wrong.
import { UnsupportedApiError } from "../obsidian-shim/unsupported";

/** Node builtins the shim intends to broker (bare names; the resolver strips any `node:` prefix). */
export const BUILTINS: ReadonlySet<string> = new Set([
  "fs",
  "fs/promises",
  "path",
  "os",
  "child_process",
  "util",
  "events",
]);

/** True when `id` (already `node:`-stripped) names a brokered Node builtin. */
export function isBuiltin(id: string): boolean {
  return BUILTINS.has(id);
}

/** Grant-check seam: broker plans (05-16) supply the real check; default denies with a loud stub anyway. */
export type GrantCheck = (resource: string, pluginId: string) => boolean;

function loudStub(id: string): Record<string, unknown> {
  const fail = (): never => {
    throw new Error(`Node builtin '${id}' is not available yet (polyfills land in 05-16).`);
  };
  return new Proxy(
    {},
    {
      get: fail,
      apply: fail,
      construct: fail,
    },
  ) as Record<string, unknown>;
}

/**
 * Build the per-runtime `nodePolyfill(id, pluginId)` dispatcher.
 *
 * Handles are memoised per `(pluginId, id)` so repeated `require('path')` — and the `node:path`
 * alias the resolver normalises to `path` — return the SAME object. `grantCheck` is accepted now
 * so the broker wiring lands without touching the resolver later; today every id yields a loud
 * stub regardless.
 */
export function createNodePolyfills(grantCheck?: GrantCheck): (id: string, pluginId: string) => unknown {
  const cache = new Map<string, unknown>();
  return (id: string, pluginId: string): unknown => {
    // Grant-check seam: broker plans (05-16) pass a real check that will swap in the live
    // polyfill. Today a grant never changes behaviour — the handle is always a loud stub.
    void (grantCheck ? grantCheck(id, pluginId) : false);
    const key = `${pluginId}\u0000${id}`;
    let handle = cache.get(key);
    if (handle === undefined) {
      handle = loudStub(id);
      cache.set(key, handle);
    }
    return handle;
  };
}

/**
 * The `electron` module shim: Lattice is Tauri, not Electron, so every member is unsupported.
 * Returns a Proxy that throws `UnsupportedApiError` on any access rather than a silent `undefined`.
 */
export function electronShim(): unknown {
  const fail = (): never => {
    throw new UnsupportedApiError("electron");
  };
  return new Proxy(
    {},
    {
      get: fail,
      apply: fail,
      construct: fail,
    },
  );
}
