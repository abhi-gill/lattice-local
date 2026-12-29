// Sanctioned compat extensions + the D-10 explorer-facade loud-fail boundary (PLGN-05, 05-17).
//
// obsidian-icon-folder (Iconize) reaches a handful of UNDOCUMENTED Obsidian members. 05-RESEARCH
// (Pattern 3) and 05-LOCKED-DECISIONS split them into two buckets:
//
//   SUPPORTED (sanctioned compat extensions — implemented as tiny, documented shims, recorded in the
//   hit log as `extension` so the honest report shows them, never silently):
//     • `app.internalPlugins.getPluginById(id) -> { enabled }`  — icon-folder probes `file-explorer`
//       and `bookmarks` (~8×). Lattice ships a native file explorer + bookmarks, so those two report
//       `enabled: true`; every other core id reports `enabled: false` (honest — Lattice has no other
//       Obsidian core plugins), never a silent `undefined`.
//     • `WorkspaceLeaf.loadIfDeferred()` — Obsidian 1.7.2 deferred-views API; icon-folder calls it
//       when `requireApiVersion('1.7.2')`. Lattice is never deferred, so it resolves immediately.
//
//   DEFERRED (D-10 — the private file-explorer DOM facade, the ONE place the shim would grow
//   open-endedly, and Lattice's native explorer already draws folder icons → would double-draw):
//     • `leaf.view.fileItems[path].{titleEl,…}` and `leaf.tabHeaderInnerIconEl`. These undocumented
//       members FAIL LOUDLY (`UnsupportedApiError`) rather than returning a half-working object — a
//       silent half-facade is the forbidden failure mode (D-01, Pitfall 3). The deferral is recorded
//       in deferred-items.md; because Lattice exposes no Obsidian `file-explorer` view leaf,
//       icon-folder's explorer-injection path finds no leaf and no-ops (no double-draw).
//
// This module stays TEXT-ONLY (no HTML sink) and in the plugin-host ESLint zone (no @tauri-apps
// import — HTTP is brokered through the typed `plugin_http` wrapper, D-04/D-07).
import type { RequestUrlParam, RequestUrlResponse } from "obsidian";
import { pluginHttp, type HttpReq } from "../../ipc/plugins";
import { compatHitLog, type HitLog } from "./hit-log";
import { UnsupportedApiError } from "./unsupported";

/** Obsidian core-plugin ids Lattice provides natively, so icon-folder's probe reports them enabled. */
export const ENABLED_CORE_PLUGINS: ReadonlySet<string> = new Set(["file-explorer", "bookmarks"]);

/** The undocumented private-explorer-DOM members deferred by D-10 (they loud-fail, never silent). */
export const EXPLORER_DOM_MEMBERS: readonly string[] = ["fileItems", "tabHeaderInnerIconEl"];

/** Human-readable list of the sanctioned compat extensions, for the per-plugin report / SUMMARY. */
export const COMPAT_EXTENSIONS: readonly string[] = [
  "app.internalPlugins.getPluginById",
  "WorkspaceLeaf.loadIfDeferred",
  "requestUrl (brokered via plugin_http)",
];

/** Record a sanctioned compat-extension use for the honest report (never a user Notice). */
function recordExtension(log: HitLog, pluginId: string, member: string): void {
  log.record({ pluginId, member, kind: "extension" });
}

/**
 * The `app.internalPlugins` compat extension: a tiny documented `getPluginById(id) -> { enabled }`.
 * `file-explorer`/`bookmarks` report enabled (Lattice provides them natively); any other id reports
 * disabled (honest — never a silent `undefined`). Every call is recorded as a compat extension.
 */
export function buildInternalPlugins(pluginId: string, log: HitLog = compatHitLog): {
  getPluginById(id: string): { enabled: boolean };
} {
  return {
    getPluginById(id: string): { enabled: boolean } {
      recordExtension(log, pluginId, "internalPlugins.getPluginById");
      return { enabled: ENABLED_CORE_PLUGINS.has(id) };
    },
  };
}

/**
 * The `loadIfDeferred()` compat extension (Obsidian 1.7.2 deferred views). Lattice views are never
 * deferred, so this resolves immediately — icon-folder awaits it then proceeds. Recorded as a compat
 * extension when a `pluginId`/`log` is supplied.
 */
export function loadIfDeferred(pluginId?: string, log: HitLog = compatHitLog): Promise<void> {
  if (pluginId) recordExtension(log, pluginId, "WorkspaceLeaf.loadIfDeferred");
  return Promise.resolve();
}

/**
 * The D-10 boundary: touching a private explorer-DOM member FAILS LOUDLY. Throwing (not a
 * half-working stub) is what keeps "silent partial support" impossible (D-01). The thrown
 * `UnsupportedApiError` names the member and cites the deferral so the failure is self-describing.
 */
export function unsupportedExplorerDom(member: string): never {
  throw new UnsupportedApiError(
    `WorkspaceLeaf.${member}`,
    `WorkspaceLeaf.${member} (the private file-explorer DOM facade) is deferred by Lattice (D-10): ` +
      `Lattice's explorer is Svelte-managed and already draws folder icons, so this undocumented ` +
      `member is not supported this phase. See deferred-items.md.`,
  );
}

/**
 * A loud-fail stand-in for the file-explorer leaf's private DOM surface. Reading any D-10 member
 * (`fileItems`, `tabHeaderInnerIconEl`) throws; this is the object a facade would hand back IF the
 * explorer injection were funded — it exists so a direct reach fails loudly instead of silently
 * returning `undefined`. Not wired onto live leaves (the shim must not grow to chase the facade).
 */
export function explorerDomFacade(): Record<string, never> {
  return new Proxy(Object.create(null) as Record<string, never>, {
    get(_t, prop) {
      if (typeof prop === "string" && EXPLORER_DOM_MEMBERS.includes(prop)) return unsupportedExplorerDom(prop);
      if (typeof prop === "string") return unsupportedExplorerDom(prop);
      return undefined;
    },
  });
}

/** Default headers → broker tuple form; keeps the brokered request shape honest (SSRF gate in Rust). */
function headerTuples(headers?: Record<string, string>): [string, string][] | undefined {
  if (!headers) return undefined;
  return Object.entries(headers);
}

/** Broker header tuples → Obsidian's `Record<string,string>` response-header shape. */
function headerRecord(headers: [string, string][]): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of headers) out[k] = v;
  return out;
}

/**
 * The `requestUrl` compat path: an Obsidian-shaped `requestUrl` BOUND to one activation's token,
 * routed through the `plugin_http` broker (D-07 — SSRF/DNS-pinned + per-plugin host allow-list in
 * Rust; grant-gated by `net`). icon-folder uses it to download an icon pack; the network effect never
 * leaves Rust. The broker body is a UTF-8 string (binary fidelity is a broker concern); `arrayBuffer`
 * is the UTF-8 encoding of that body. Recorded as a compat extension on each call.
 */
export function makeRequestUrl(token: string, pluginId: string, log: HitLog = compatHitLog) {
  return async function requestUrl(request: RequestUrlParam | string): Promise<RequestUrlResponse> {
    recordExtension(log, pluginId, "requestUrl");
    const param: RequestUrlParam = typeof request === "string" ? { url: request } : request;
    const body = typeof param.body === "string" ? param.body : param.body ? new TextDecoder().decode(param.body) : null;
    const req: HttpReq = {
      method: param.method ?? "GET",
      url: param.url,
      headers: headerTuples(param.headers),
      body,
    };
    const resp = await pluginHttp(token, req);
    const text = resp.body;
    const response: RequestUrlResponse = {
      status: resp.status,
      headers: headerRecord(resp.headers),
      text,
      get json() {
        return JSON.parse(text);
      },
      arrayBuffer: new TextEncoder().encode(text).buffer,
    };
    // Obsidian's default is to throw on a 400+ status unless `throw: false` was passed.
    if (param.throw !== false && resp.status >= 400) {
      throw new Error(`requestUrl: ${req.method} ${req.url} -> ${resp.status}`);
    }
    return response;
  };
}
