// `process` shim + lazy `Buffer` (05-16, D-14). Wrapper-scoped, never a global (anti-pattern avoided).
//
// obsidian-git reads `process.{platform,env,cwd,type,domain}` (118 `Buffer` refs via simple-git).
// `process` is a MINIMAL, scrubbed shim: `platform` from the activation context (D-13), `env` an
// inert empty object (no host env is leaked to plugin code — T-05-16-2), `cwd()` the vault base path.
// `type`/`domain` are intentionally `undefined` so the plugin's Electron-only branches never fire.
//
// `Buffer` is the `buffer` package (6.0.3, D-14), loaded via a DYNAMIC `import()` ONLY — there is no
// top-level `import … from "buffer"`, so the 4 MB module is code-split out of the main chunk and is
// injected ONLY into a plugin's wrapper scope (never `window.Buffer`). simple-git needs the real
// `Buffer.concat`/`toString('utf8')` edge cases, which Node-polyfilled byte handling must preserve.

export interface ProcessContext {
  platform: string;
  /** The vault base path `process.cwd()` reports (the only cwd a plugin legitimately sees). */
  cwd: string;
  /** Scrubbed env; defaults to an empty, frozen object so no host variable leaks (T-05-16-2). */
  env?: Record<string, string>;
}

/** A Node `Buffer` instance subset (it IS a Uint8Array with an encoding-aware `toString`). */
export type BufferInstance = Uint8Array & { toString(encoding?: string): string };

/** The `buffer` package's `Buffer` constructor subset the polyfills call. */
export interface BufferCtor {
  from(data: string | ArrayBuffer | Uint8Array | readonly number[], encoding?: string): BufferInstance;
  concat(list: readonly Uint8Array[], totalLength?: number): BufferInstance;
  isBuffer(obj: unknown): boolean;
  alloc(size: number): BufferInstance;
}

/** Build the per-plugin `process` wrapper param. Reads are safe; it exposes nothing privileged. */
export function makeProcess(ctx: ProcessContext): Record<string, unknown> {
  const env = Object.freeze({ ...(ctx.env ?? {}) });
  return {
    platform: ctx.platform,
    arch: ctx.platform === "win32" ? "x64" : "arm64",
    env,
    argv: [] as string[],
    argv0: "lattice",
    execPath: "",
    version: "",
    versions: {} as Record<string, string>,
    pid: 0,
    title: "lattice",
    browser: false,
    // Electron sets these; leaving them undefined keeps the plugin on its non-Electron code paths.
    type: undefined,
    domain: undefined,
    cwd: () => ctx.cwd,
    chdir: () => {
      throw new Error("process.chdir is not available in the Lattice plugin host.");
    },
    nextTick: (cb: (...a: unknown[]) => void, ...a: unknown[]): void => void queueMicrotask(() => cb(...a)),
    hrtime: Object.assign(
      (prev?: [number, number]): [number, number] => {
        const now = (globalThis.performance?.now?.() ?? Date.now()) * 1e6;
        const sec = Math.floor(now / 1e9);
        const nano = Math.floor(now % 1e9);
        if (prev) return [sec - prev[0], nano - prev[1]];
        return [sec, nano];
      },
      { bigint: (): bigint => BigInt(Math.floor((globalThis.performance?.now?.() ?? Date.now()) * 1e6)) },
    ),
    on: () => {},
    once: () => {},
    off: () => {},
    removeListener: () => {},
    emit: () => false,
    exit: () => {
      throw new Error("process.exit is not available in the Lattice plugin host.");
    },
  };
}

// ─── lazy Buffer (dynamic import only; wrapper-scoped) ──────────────────────────────────────────

interface BufferModule {
  Buffer: BufferCtor;
}

let bufferImpl: BufferCtor | undefined;
let bufferLoading: Promise<BufferCtor> | undefined;

/** True once the `buffer` package has been dynamically imported. */
export function isBufferLoaded(): boolean {
  return bufferImpl !== undefined;
}

/**
 * Dynamically import the `buffer` package ON FIRST USE and cache its `Buffer`. The host (05-16
 * convergence) awaits this before activating a Buffer-using plugin so the wrapper param is ready.
 * The dynamic `import()` is what code-splits `buffer` out of the main chunk.
 */
export async function loadBuffer(): Promise<BufferCtor> {
  if (bufferImpl) return bufferImpl;
  if (!bufferLoading) {
    // Dynamic import (no static `import … from "buffer"`): keeps buffer lazy + out of the main chunk.
    bufferLoading = import("buffer").then((mod) => {
      const impl = (mod as unknown as BufferModule).Buffer ?? (mod as { default?: BufferModule }).default?.Buffer;
      if (!impl) throw new Error("buffer package did not export Buffer");
      bufferImpl = impl;
      return impl;
    });
  }
  return bufferLoading;
}

/**
 * The `Buffer` to inject as the wrapper param. Prefers the lazily-loaded `buffer` package; falls
 * back to a host `globalThis.Buffer` when present (Node/jsdom test env) so sync callers still work
 * before `loadBuffer()` resolves. Returns `undefined` only in a webview that has neither yet.
 */
export function bufferSync(): BufferCtor | undefined {
  return bufferImpl ?? (globalThis as { Buffer?: BufferCtor }).Buffer;
}
