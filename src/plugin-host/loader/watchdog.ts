// Activation watchdog (PLGN-07, kill-switch design step 3; D-01).
//
// In a single realm a plugin that hangs or crashes DURING load cannot be preempted — so we detect it
// across launches instead. Just before a plugin's `onload` we persist an `activating:<id>` marker in
// the Rust-held app-data KV; after the workspace reaches `onLayoutReady` we clear it. If, on the NEXT
// launch, the marker is STILL set, the plugin crashed or hung while loading last time — the boot gate
// (safe-mode.ts) then starts it disabled and tells the user, so one bad plugin can never wedge the
// app into a crash-on-load loop (threat T-05-19-2).
//
// The marker lives in the SAME Rust KV the kill-switch `disabled` flag uses (readable in Rust before
// the webview loads any plugin), reached through the existing `app_state_get`/`app_state_set` command
// — no new broker command (D-04). This module performs no eval and holds no privilege itself.
import { getAppState, setAppState } from "../../ipc/state";

/** KV access seam (defaults to the real app_state_get/app_state_set). Tests inject in-memory stores. */
export interface WatchdogDeps {
  getState?: (key: string) => Promise<string | null>;
  setState?: (key: string, value: string) => Promise<void>;
}

/** The app-data KV key carrying the "is this plugin mid-activation?" marker for `id`. */
export function activatingKey(id: string): string {
  return `plugin:${id}:activating`;
}

function get(deps: WatchdogDeps): (key: string) => Promise<string | null> {
  return deps.getState ?? getAppState;
}

function set(deps: WatchdogDeps): (key: string, value: string) => Promise<void> {
  return deps.setState ?? setAppState;
}

/** Persist the `activating:<id>` marker. MUST be awaited BEFORE the plugin's `onload` runs. */
export async function markActivating(id: string, deps: WatchdogDeps = {}): Promise<void> {
  await set(deps)(activatingKey(id), "true");
}

/** Clear the marker. Called after the workspace reaches `onLayoutReady` (a clean, complete load). */
export async function clearActivating(id: string, deps: WatchdogDeps = {}): Promise<void> {
  await set(deps)(activatingKey(id), "false");
}

/** True iff a stale `activating:<id>` marker survives from a previous launch (crashed/hung on load). */
export async function hasStaleActivation(id: string, deps: WatchdogDeps = {}): Promise<boolean> {
  return (await get(deps)(activatingKey(id))) === "true";
}

/**
 * Run `activate` under the watchdog marker. The marker is persisted BEFORE activation and the clear
 * is deferred to `onLayoutReady`, so:
 *   - a hang/crash during load leaves the marker set -> next launch starts the plugin in safe mode;
 *   - a clean load clears it once the layout is ready.
 * `activate` is expected to CONTAIN its own errors (loader/activate.ts never rethrows); whatever it
 * returns is passed straight back. The marker is intentionally NOT cleared on a failed/throwing load
 * — a plugin that never reached `onLayoutReady` is treated as crashed-on-load next launch.
 */
export async function runUnderWatchdog<T>(
  id: string,
  activate: () => Promise<T>,
  onLayoutReady: (cb: () => void) => void,
  deps: WatchdogDeps = {},
): Promise<T> {
  await markActivating(id, deps);
  const result = await activate();
  onLayoutReady(() => {
    void clearActivating(id, deps);
  });
  return result;
}
