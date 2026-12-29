// The no-eval CJS define registry (Pattern 1, D-02, Spike S1).
//
// The Rust custom-URI-scheme handler (proven in S1) serves hash-pinned plugin bytes wrapped as:
//
//   window.__latticeDefine("<id>", function(module, exports, require, process, Buffer, global,
//                                            setImmediate, __dirname, __filename) { <main.js> });
//
// loaded via a `<script src="lattice-plugin://…/main.js">` tag. The factory is NEVER eval'd here:
// it arrives as real script, CSP-safe (`script-src 'self' lattice-plugin:`, no 'unsafe-eval'). This
// module just stores the factory so `activate()` can invoke it with a per-plugin require + the
// Node-global shadows. Do NOT define `window.require` or a global `process` — Node globals are
// shadowed per-plugin through the factory PARAMETERS only (anti-pattern avoided).

/** The per-plugin `require` function (built by `requireFor` in the require-shim). */
export type PluginRequire = (raw: string) => unknown;

/**
 * The CJS wrapper factory the Rust scheme serves. The nine parameters shadow Node globals for the
 * plugin's module scope and all its closures (D-02); the handler controls this exact signature.
 */
export type PluginFactory = (
  module: { exports: unknown },
  exports: unknown,
  require: PluginRequire,
  process: unknown,
  Buffer: unknown,
  global: unknown,
  setImmediate: (callback: (...args: unknown[]) => void, ...args: unknown[]) => number,
  __dirname: string,
  __filename: string,
) => void;

const factories = new Map<string, PluginFactory>();

/** Store a plugin factory under its curated id. Called by `window.__latticeDefine` from the served script. */
export function defineFactory(id: string, factory: PluginFactory): void {
  factories.set(id, factory);
}

/** Retrieve a previously-defined factory, or undefined if the scheme has not served it yet. */
export function takeFactory(id: string): PluginFactory | undefined {
  return factories.get(id);
}

/** True if a factory for this id has been defined. */
export function hasFactory(id: string): boolean {
  return factories.has(id);
}

interface DefineGlobal {
  __latticeDefine?: (id: string, factory: PluginFactory) => void;
}

/**
 * Expose `window.__latticeDefine` so the served scripts can register their factories. Idempotent.
 * (Not `window.require`/global `process` — those stay per-plugin, D-02.)
 */
export function installDefine(target: DefineGlobal = window as unknown as DefineGlobal): void {
  target.__latticeDefine = defineFactory;
}
