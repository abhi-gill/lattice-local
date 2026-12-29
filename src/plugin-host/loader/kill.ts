// The kill-switch orchestration (PLGN-07, kill-switch design steps 1-2; Pattern 4; D-01).
//
// `kill()` is the SOFT + RUST kill: the two layers that CAN run cleanly in a single realm.
//   1. SOFT (in-realm): `plugin.dispose()` runs the Component tree LIFO, reversing every tracked
//      effect — commands leave the registry, views are unregistered, editor extensions are spliced
//      out of the `pluginExtensions` compartment (and live editors reconfigured), ribbon/status-bar/
//      setting-tab DOM is removed, and tracked timers/listeners are cleared (component.ts/activate.ts).
//   2. RUST: `plugin_deactivate(id)` persists `disabled:true` FIRST (so the decision survives a crash
//      mid-kill), then revokes the activation token (every brokered call fails immediately) and kills
//      any tracked child processes (05-09 `ChildTracker::kill_id`). The Rust step is idempotent.
//
// What `kill()` CANNOT do is stop a plugin stuck in a synchronous loop — in-realm JS cannot be
// preempted (D-01). That is the HARD kill ("Disable and reload app"), which lives in safe-mode.ts and
// reverses this ordering (persist-disabled in Rust FIRST, then reload the webview — the only true kill).
import { deactivatePlugin } from "../../ipc/plugins";

/** The minimum an active plugin must expose to be killed: its id + a soft-teardown disposer. */
export interface KillablePlugin {
  /** Curated plugin id (the Rust kill path keys off this, never a token). */
  readonly pluginId: string;
  /** Reverse every in-realm effect (Component tree unload + tracked timers). Idempotent. */
  dispose(): void;
}

/** Seam for tests: override the Rust deactivate broker (defaults to the real `plugin_deactivate`). */
export interface KillDeps {
  deactivate?: (id: string) => Promise<void>;
}

/**
 * Soft-then-Rust kill (PLGN-07). Safe to call more than once: the Component unload guards on
 * `_loaded` and the timer disposer clears emptied sets, so a second `dispose()` is a no-op; the Rust
 * `plugin_deactivate` is itself idempotent (a second call is a success no-op). Resolves once the Rust
 * side has persisted `disabled`, revoked the token, and killed tracked children.
 */
export async function kill(plugin: KillablePlugin, deps: KillDeps = {}): Promise<void> {
  const deactivate = deps.deactivate ?? deactivatePlugin;
  // 1. Soft: reverse all in-realm effects LIFO (commands/views/editor-extensions/styles/timers).
  plugin.dispose();
  // 2. Rust: persist-disabled-first, revoke token, kill children (idempotent, crash-durable).
  await deactivate(plugin.pluginId);
}
