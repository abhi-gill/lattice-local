// The `obsidian` module the require shim hands to each plugin (Pattern 3, D-01, PLGN-05 crit 1).
//
// ─── REGISTRY CONTRACT (read before adding members) ────────────────────────────────────────────
// The obsidian module is a Proxy over a REGISTRY (`Map<name, impl>`). Later facade plans
// (05-11/05-12/05-13 …) add implemented members by calling `register(name, impl)` — they do NOT
// edit the Proxy wiring in this file. The get trap resolves a member in three tiers:
//
//   1. REGISTERED      => return the implementation verbatim (no hit).
//   2. DOCUMENTED but not registered (name ∈ obsidian.d.ts export set) => a loud stub whose
//      call / `new` throws UnsupportedApiError and records an "unsupported" compat hit. A bare
//      property READ does not throw and does not record (feature-detection stays quiet).
//   3. UNKNOWN (name ∉ the d.ts) => `undefined`, recorded as an "unknown" hit. Plugins legitimately
//      feature-detect unknown members, so this must be a silent-to-the-plugin `undefined`, never a
//      throw — but it IS logged so the compat report stays honest (Pitfall 3).
//
// This keeps "documented API never silently returns undefined" (the loud-fail invariant) while
// still letting plugins probe for members that do not exist.
import { Component } from "./component";
import { compatHitLog, type HitLog } from "./hit-log";
import { OBSIDIAN_EXPORTS } from "./obsidian-exports";
import { Plugin } from "./plugin";
import { unsupportedClass } from "./unsupported";

/** name => implementation. Facade plans add more via `register()`; the core lifecycle lands here. */
const registry = new Map<string, unknown>();

// Core lifecycle classes are always implemented (not facades): plugins `extends Plugin` /
// `extends Component`, so these must resolve to Lattice's own classes, never a loud stub.
registry.set("Component", Component);
registry.set("Plugin", Plugin);

/** Register an implemented obsidian member. Idempotent (last registration wins). */
export function register(name: string, impl: unknown): void {
  registry.set(name, impl);
}

/** True when a member has an implementation registered. */
export function isRegistered(name: string): boolean {
  return registry.has(name);
}

/**
 * The names of every obsidian member currently implemented (tier-1 of the registry), sorted. The
 * set is populated by the self-registering shim modules' import side effects (see bootstrap.ts) and
 * by `createApp` (per-activation `requestUrl`). The compat-report baseline generator (05-20) reads
 * this so `implemented.json` is derived FROM the registry and cannot silently drift (Pitfall 3).
 */
export function registeredNames(): string[] {
  return [...registry.keys()].sort((a, b) => a.localeCompare(b));
}

// Property names that are JS-internal protocol probes, never obsidian members. Returning
// `undefined` for these without logging avoids noise (e.g. when the module is inspected/awaited).
const PROTOCOL_PROBES = new Set<PropertyKey>(["then", "catch", "finally", Symbol.toPrimitive, Symbol.iterator]);

/**
 * Build the loud-fail `obsidian` module object for one plugin.
 *
 * @param pluginId attributes every compat hit to the plugin that caused it.
 * @param log      hit log to record into (defaults to the process-wide `compatHitLog`).
 */
export function obsidianModule(pluginId: string, log: HitLog = compatHitLog): Record<string, unknown> {
  // Memoise loud stubs per member so repeated reads return a stable handle (identity for
  // feature-detection comparisons) and so one stub records through the shared hit log.
  const stubs = new Map<string, unknown>();

  return new Proxy(Object.create(null) as Record<string, unknown>, {
    get(_target, prop) {
      if (typeof prop !== "string" || PROTOCOL_PROBES.has(prop)) return undefined;

      if (registry.has(prop)) return registry.get(prop);

      if (OBSIDIAN_EXPORTS.has(prop)) {
        let stub = stubs.get(prop);
        if (stub === undefined) {
          stub = unsupportedClass(prop, () =>
            log.record({ pluginId, member: prop, kind: "unsupported" }),
          );
          stubs.set(prop, stub);
        }
        return stub;
      }

      // Unknown member: plugins feature-detect these, so return undefined — but log it.
      log.record({ pluginId, member: prop, kind: "unknown" });
      return undefined;
    },
    has(_target, prop) {
      // `in` checks: documented or registered members report present; unknown report absent.
      return typeof prop === "string" && (registry.has(prop) || OBSIDIAN_EXPORTS.has(prop));
    },
  });
}
