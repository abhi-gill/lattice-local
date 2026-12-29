// Global + per-plugin safe mode and the "Disable and reload app" hard kill (PLGN-07, kill-switch
// design steps 3-4; D-01).
//
// The boot gate, mirrored from the Rust `plugin_host::safe_mode` decision (the authoritative copy,
// readable in Rust before the webview loads any plugin): a plugin may start only when it is NOT in
// global safe mode, NOT disabled (the durable kill-switch flag persisted by `plugin_deactivate`),
// and NOT carrying a stale `activating:<id>` watchdog marker (crashed/hung on load last launch).
//
// The HARD kill: a plugin stuck in a synchronous loop cannot be torn down in-realm (D-01), so the
// only true kill is to persist `disabled:true` in Rust FIRST and then reload the webview. The
// ordering is the inverse of the SOFT kill (kill.ts: soft-then-Rust) and is load-bearing — the flag
// MUST be durable before the realm is torn down, so the plugin stays disabled on the reload.
//
// All state lives in the Rust-held app-data KV, reached through the existing app_state_get/set
// command (no new broker command, D-04) and the `plugin_deactivate` broker (which persists disabled
// first, then revokes the token + kills children).
import { deactivatePlugin } from "../../ipc/plugins";
import { getAppState, setAppState } from "../../ipc/state";
import { activatingKey, clearActivating, hasStaleActivation, type WatchdogDeps } from "./watchdog";

/** The global KV key: when `"true"`, the app launches with every plugin disabled. */
export const GLOBAL_SAFE_MODE_KEY = "plugins:safe_mode";

/** The per-plugin durable kill flag (same key `plugin_deactivate` writes in Rust, `plugin:<id>:*`). */
export function disabledKey(id: string): string {
  return `plugin:${id}:disabled`;
}

/** Why a plugin is held back at boot, mirroring the Rust `BlockReason`. `null` == it loads. */
export type BootBlock = "global-safe-mode" | "disabled" | "crashed-on-load" | null;

/** A per-plugin boot decision: whether to load it, why not, and a user-facing notice if held back. */
export interface BootDecision {
  id: string;
  load: boolean;
  reason: BootBlock;
  /** Honest user-facing message when the plugin is held back (null when it loads). */
  notice: string | null;
}

/** KV + broker + reload seams. All default to the real app wiring; tests inject fakes. */
export interface SafeModeDeps extends WatchdogDeps {
  /** Persist `disabled:true` in Rust (revokes token + kills children). Defaults to plugin_deactivate. */
  deactivate?: (id: string) => Promise<void>;
  /** Reload the webview — the only true kill for a sync busy-loop. Defaults to a full page reload. */
  reload?: () => void;
}

function get(deps: SafeModeDeps): (key: string) => Promise<string | null> {
  return deps.getState ?? getAppState;
}

function set(deps: SafeModeDeps): (key: string, value: string) => Promise<void> {
  return deps.setState ?? setAppState;
}

/** Whether the global safe-mode toggle is on (all plugins held back this launch). */
export async function isGlobalSafeMode(deps: SafeModeDeps = {}): Promise<boolean> {
  return (await get(deps)(GLOBAL_SAFE_MODE_KEY)) === "true";
}

/** Set the global safe-mode toggle (persisted in Rust; read before the next launch loads plugins). */
export async function setGlobalSafeMode(on: boolean, deps: SafeModeDeps = {}): Promise<void> {
  await set(deps)(GLOBAL_SAFE_MODE_KEY, on ? "true" : "false");
}

/** Whether this plugin carries the durable `disabled` flag (the kill-switch decision). */
export async function isDisabled(id: string, deps: SafeModeDeps = {}): Promise<boolean> {
  return (await get(deps)(disabledKey(id))) === "true";
}

/**
 * The boot gate for one plugin, mirroring `plugin_host::safe_mode::block_reason` (same precedence:
 * global safe mode > disabled > stale activation marker). Returns `null` when the plugin may load.
 */
export async function bootBlockReason(id: string, deps: SafeModeDeps = {}): Promise<BootBlock> {
  if (await isGlobalSafeMode(deps)) return "global-safe-mode";
  if (await isDisabled(id, deps)) return "disabled";
  if (await hasStaleActivation(id, deps)) return "crashed-on-load";
  return null;
}

/** Convenience: whether this plugin may load at boot (no block reason). */
export async function shouldLoad(id: string, deps: SafeModeDeps = {}): Promise<boolean> {
  return (await bootBlockReason(id, deps)) === null;
}

function noticeFor(id: string, reason: Exclude<BootBlock, null>): string {
  switch (reason) {
    case "global-safe-mode":
      return `Safe mode is on — "${id}" and all other plugins are disabled this session.`;
    case "disabled":
      return `"${id}" is disabled. Re-enable it in plugin settings to load it.`;
    case "crashed-on-load":
      return `"${id}" failed to load last time (it crashed or hung during startup), so Lattice started it in safe mode and disabled it. Re-enable it in plugin settings to try again.`;
  }
}

/**
 * Decide the boot fate of each plugin (the webview calls this BEFORE mounting any plugin). A plugin
 * held back by a STALE ACTIVATION MARKER is additionally made durably disabled (and its marker
 * cleared), so the recovery is sticky and the next launch sees a clean `disabled` rather than
 * re-triggering crash recovery. Global-safe-mode and already-disabled plugins are left untouched.
 */
export async function planPluginBoot(ids: string[], deps: SafeModeDeps = {}): Promise<BootDecision[]> {
  const decisions: BootDecision[] = [];
  for (const id of ids) {
    const reason = await bootBlockReason(id, deps);
    if (reason === null) {
      decisions.push({ id, load: true, reason: null, notice: null });
      continue;
    }
    if (reason === "crashed-on-load") {
      // Make the crash recovery durable: disable the plugin and clear the stale marker so the next
      // launch simply sees a clean `disabled` (no repeated crash-recovery churn).
      await set(deps)(disabledKey(id), "true");
      await clearActivating(id, deps);
    }
    decisions.push({ id, load: false, reason, notice: noticeFor(id, reason) });
  }
  return decisions;
}

/**
 * The HARD kill (PLGN-07, design step 3): persist `disabled:true` in Rust FIRST, THEN reload the
 * webview. For a plugin stuck in a synchronous loop this is the ONLY true kill — the reload destroys
 * the hung realm and, because the disable was made durable first, the boot gate keeps the plugin off
 * on the way back up. The ordering is asserted by the tests and MUST NOT be reversed.
 */
export async function disableAndReload(id: string, deps: SafeModeDeps = {}): Promise<void> {
  const deactivate = deps.deactivate ?? deactivatePlugin;
  const reload = deps.reload ?? ((): void => window.location.reload());
  await deactivate(id); // persists disabled:true FIRST (crash-durable), then revoke + child-kill
  reload(); // only now tear down the realm — the plugin stays disabled on the way back up
}

/** Re-export the watchdog marker key so the boot wiring can reference a single source of truth. */
export { activatingKey };
