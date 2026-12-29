// The CommonJS `require` resolver handed to each plugin (Pattern 2, D-01/D-02/D-07).
//
// This is the Obsidian-equivalent module resolver. For a given plugin it returns:
//   - `obsidian`              => the loud-fail obsidian shim (runtime-provided, per plugin)
//   - a SHARED CM/Lezer key   => the editor's OWN module object (identity — Pitfall 2)
//   - a Node builtin          => a grant-checked, token-bound polyfill (loud stub until 05-16)
//   - `electron`              => the loud electron shim (Lattice is Tauri, not Electron)
//   - an uncovered @codemirror/* or @lezer/* => UnsupportedApiError (never a silent miss)
//   - anything else           => `Error("Cannot find module '<raw>'")`
//
// The resolver itself holds no privilege: every effectful path is delegated to the runtime the
// loader builds, which is where the per-activation token and grant checks live.
import { TARGET_API, UnsupportedApiError } from "../obsidian-shim/unsupported";
import { isBuiltin } from "./builtins";
import { isShared, SHARED } from "./cm-modules";

/** Effectful dependencies the loader supplies; keeps the resolver privilege-free and testable. */
export interface PluginRuntime {
  /** The loud-fail `obsidian` module for this plugin. */
  obsidian: (pluginId: string) => unknown;
  /** Grant-checked, token-bound Node builtin polyfill (loud stub until 05-16). */
  nodePolyfill: (id: string, pluginId: string) => unknown;
  /** The `electron` loud shim. */
  electronShim: (pluginId: string) => unknown;
}

/**
 * Build the `require(raw)` function for one plugin. The returned function is what the CJS wrapper
 * receives as its `require` parameter (never the host's real module system).
 */
export function requireFor(pluginId: string, runtime: PluginRuntime): (raw: string) => unknown {
  return (raw: string): unknown => {
    const id = raw.replace(/^node:/, "");

    if (id === "obsidian") return runtime.obsidian(pluginId);
    if (isShared(id)) return SHARED[id];
    if (isBuiltin(id)) return runtime.nodePolyfill(id, pluginId);
    if (id === "electron") return runtime.electronShim(pluginId);
    if (id.startsWith("@codemirror/") || id.startsWith("@lezer/")) {
      throw new UnsupportedApiError(raw, `module '${raw}' is not provided by Lattice (target API ${TARGET_API}).`);
    }
    throw new Error(`Cannot find module '${raw}'`);
  };
}
