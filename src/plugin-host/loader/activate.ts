// CJS plugin activation (Pattern 1 + Pattern 4, D-01/D-02, PLGN-07).
//
// `activate()` takes a factory already stored by `window.__latticeDefine` (served by the Rust
// scheme, S1), invokes it with the nine Node-shadowing wrapper params, pulls the plugin class off
// `module.exports` (accepting both `module.exports = Class` and `exports.default = Class`), news it
// with `(app, manifest)`, then awaits `onload()` inside a try/catch. A throw anywhere in load is
// CONTAINED: it is reported as a failed activation, never rethrown past `activate` (PLGN-07, the
// throws-on-load path). Every activation returns a `dispose()` root that reverses the Component
// tree and clears the plugin's tracked timers.
import type { App, PluginManifest } from "obsidian";
import { Plugin, setPluginHost, type PluginHost } from "../obsidian-shim/plugin";
import { takeFactory, type PluginRequire } from "./define";

/** The shadowed Node globals + the setImmediate param, plus a timer-disposer for the kill path. */
interface WrapperGlobals {
  process: unknown;
  buffer: unknown;
  global: unknown;
  setImmediate: (callback: (...args: unknown[]) => void, ...args: unknown[]) => number;
  /** Clear every timer/immediate this plugin created via the shadowed handles (best-effort). */
  disposeTimers: () => void;
}

/**
 * Build the per-plugin Node-global shadows and tracked timers (Pattern 4, best-effort).
 *
 * The wrapper signature (D-02) exposes only `process`, `Buffer`, `global`, `setImmediate` — so bare
 * `setTimeout`/`setInterval` in a single realm cannot be shadowed without eval (forbidden). We
 * therefore track what we CAN: `setImmediate`, and `global.setTimeout`/`setInterval`/`rAF` (the
 * Node-style path), clearing them on dispose so a killed plugin's stray timers stop. `process`/
 * `Buffer` are minimal, non-loud shims here; 05-16 fills the real Node polyfills.
 */
function buildWrapperGlobals(
  overrides?: Partial<Pick<WrapperGlobals, "process" | "buffer" | "global" | "setImmediate">>,
): WrapperGlobals {
  const timeouts = new Set<number>();
  const intervals = new Set<number>();
  const frames = new Set<number>();

  const trackedSetTimeout = (cb: (...a: unknown[]) => void, ms?: number, ...a: unknown[]): number => {
    const idn = window.setTimeout(cb as TimerHandler, ms, ...a);
    timeouts.add(idn);
    return idn;
  };
  const trackedSetInterval = (cb: (...a: unknown[]) => void, ms?: number, ...a: unknown[]): number => {
    const idn = window.setInterval(cb as TimerHandler, ms, ...a);
    intervals.add(idn);
    return idn;
  };
  const trackedRaf = (cb: FrameRequestCallback): number => {
    const idn = window.requestAnimationFrame(cb);
    frames.add(idn);
    return idn;
  };
  const tracked: Record<string, unknown> = {
    setTimeout: trackedSetTimeout,
    setInterval: trackedSetInterval,
    clearTimeout: (idn: number) => {
      timeouts.delete(idn);
      window.clearTimeout(idn);
    },
    clearInterval: (idn: number) => {
      intervals.delete(idn);
      window.clearInterval(idn);
    },
    requestAnimationFrame: trackedRaf,
    cancelAnimationFrame: (idn: number) => {
      frames.delete(idn);
      window.cancelAnimationFrame(idn);
    },
  };

  const setImmediate =
    overrides?.setImmediate ??
    ((cb: (...a: unknown[]) => void, ...a: unknown[]): number => trackedSetTimeout(() => cb(...a), 0));

  const buffer = overrides?.buffer ?? (globalThis as { Buffer?: unknown }).Buffer;

  const globalProxy =
    overrides?.global ??
    new Proxy(globalThis, {
      get(target, prop) {
        if (typeof prop === "string" && prop in tracked) return tracked[prop];
        // `global.Buffer` must be the real Buffer WITH its statics (isBuffer/from/concat) — obsidian-git
        // uses `global.Buffer` on desktop (05-16). Return the injected/host Buffer verbatim.
        if (prop === "Buffer" && buffer !== undefined) return buffer;
        const value = Reflect.get(target, prop);
        // Bind host METHODS (they need `this === globalThis`, e.g. fetch/btoa), but NEVER constructors:
        // `Fn.bind()` returns a new function that DROPS static props, which would strip Buffer.isBuffer,
        // Array.from, Promise.resolve, etc. Constructors own a `prototype`; bound/arrow host methods do not.
        if (typeof value === "function") {
          const fn = value as { prototype?: unknown } & ((...a: unknown[]) => unknown);
          return fn.prototype === undefined ? fn.bind(target) : fn;
        }
        return value;
      },
    });

  const process =
    overrides?.process ?? {
      platform: "darwin",
      env: {} as Record<string, string>,
      argv: [] as string[],
      cwd: () => "/",
      nextTick: (cb: (...a: unknown[]) => void, ...a: unknown[]) => queueMicrotask(() => cb(...a)),
    };

  const disposeTimers = (): void => {
    for (const idn of timeouts) window.clearTimeout(idn);
    for (const idn of intervals) window.clearInterval(idn);
    for (const idn of frames) window.cancelAnimationFrame(idn);
    timeouts.clear();
    intervals.clear();
    frames.clear();
  };

  return { process, buffer, global: globalProxy, setImmediate, disposeTimers };
}

/** Everything `activate` needs from the caller; keeps the loader privilege-free and testable. */
export interface ActivateDeps {
  /** The App handed to the plugin constructor. */
  app: App;
  /** Per-plugin require built by `requireFor(pluginId, runtime)`. */
  require: PluginRequire;
  /** Effect sink carrying the Rust-minted token; attached before onload. */
  host: PluginHost;
  /** Optional overrides for the shadowed Node globals (process/Buffer/global/setImmediate). */
  globals?: Partial<Pick<WrapperGlobals, "process" | "buffer" | "global" | "setImmediate">>;
}

/** Outcome of an activation. `status: "failed"` carries the contained error; load never rethrows. */
export interface ActivationResult {
  pluginId: string;
  plugin?: Plugin;
  status: "loaded" | "failed";
  error?: unknown;
  /** Reverse everything: unload the Component tree and clear tracked timers. Idempotent. */
  dispose(): void;
}

/**
 * Activate the plugin whose factory was served under `id`.
 * @throws if no factory was defined for `id` (the scheme must serve `<id>/main.js` first).
 */
export async function activate(id: string, manifest: PluginManifest, deps: ActivateDeps): Promise<ActivationResult> {
  const factory = takeFactory(id);
  if (!factory) {
    throw new Error(`No plugin factory defined for '${id}'. The loader must serve ${id}/main.js first.`);
  }

  const globals = buildWrapperGlobals(deps.globals);
  const module: { exports: unknown } = { exports: {} };
  const baseDir = `/plugins/${id}`;

  // 1. Run the CJS wrapper. A throw at module top-level is contained.
  try {
    factory(
      module,
      module.exports,
      deps.require,
      globals.process,
      globals.buffer,
      globals.global,
      globals.setImmediate,
      baseDir,
      `${baseDir}/main.js`,
    );
  } catch (error) {
    return { pluginId: id, status: "failed", error, dispose: globals.disposeTimers };
  }

  // 2. Resolve the plugin class, accepting both CJS export forms:
  //    `module.exports = Class` and `module.exports.default = Class`.
  const exports = module.exports as { default?: unknown };
  const PluginClass = (exports.default ?? exports) as new (app: App, manifest: PluginManifest) => Plugin;

  let plugin: Plugin;
  try {
    plugin = new PluginClass(deps.app, manifest);
  } catch (error) {
    return { pluginId: id, status: "failed", error, dispose: globals.disposeTimers };
  }

  setPluginHost(plugin, deps.host);

  const dispose = (): void => {
    try {
      plugin.unload();
    } catch {
      // Teardown must not throw (PLGN-07); a faulty onunload cannot block the kill path.
    }
    globals.disposeTimers();
  };

  // 3. Mark loaded (mirrors Component.load without double-invoking onload) and await onload.
  //    A throw here is contained and reported — never rethrown past activate.
  plugin._loaded = true;
  try {
    await plugin.onload();
  } catch (error) {
    return { pluginId: id, plugin, status: "failed", error, dispose };
  }

  return { pluginId: id, plugin, status: "loaded", dispose };
}
