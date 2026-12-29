// Pure-JS `util` + `events` polyfills (05-16). NO IPC, NO grant — language utilities only.
//
// obsidian-git `require('node:events').EventEmitter` (simple-git's child/stream events extend it) and
// `require('node:util').isDeepStrictEqual` (plus `promisify`/`inherits`/`format` other bundles reach
// for). The webview has no Node `events`/`util`, so these are self-contained implementations. The
// EventEmitter is a faithful subset (on/once/off/emit/listeners + prepend + error semantics) — enough
// for simple-git's stdout/stderr/`exit`/`close`/`error` plumbing routed through the exec broker.

type Listener = (...args: unknown[]) => void;

/** Node-compatible EventEmitter subset (the members simple-git + stream consumers actually use). */
export class EventEmitter {
  private _events = new Map<string | symbol, Listener[]>();
  private _maxListeners = 10;

  static defaultMaxListeners = 10;
  /** Node exposes the class on itself (`require('events').EventEmitter === require('events')`). */
  static EventEmitter: typeof EventEmitter;

  setMaxListeners(n: number): this {
    this._maxListeners = n;
    return this;
  }
  getMaxListeners(): number {
    return this._maxListeners;
  }

  private _add(type: string | symbol, fn: Listener, prepend: boolean): this {
    const list = this._events.get(type) ?? [];
    if (prepend) list.unshift(fn);
    else list.push(fn);
    this._events.set(type, list);
    this.emit("newListener", type, fn);
    return this;
  }

  on(type: string | symbol, fn: Listener): this {
    return this._add(type, fn, false);
  }
  addListener(type: string | symbol, fn: Listener): this {
    return this._add(type, fn, false);
  }
  prependListener(type: string | symbol, fn: Listener): this {
    return this._add(type, fn, true);
  }

  once(type: string | symbol, fn: Listener): this {
    const wrap = (...args: unknown[]): void => {
      this.off(type, wrap);
      fn(...args);
    };
    (wrap as unknown as { listener: Listener }).listener = fn;
    return this._add(type, wrap, false);
  }
  prependOnceListener(type: string | symbol, fn: Listener): this {
    const wrap = (...args: unknown[]): void => {
      this.off(type, wrap);
      fn(...args);
    };
    (wrap as unknown as { listener: Listener }).listener = fn;
    return this._add(type, wrap, true);
  }

  off(type: string | symbol, fn: Listener): this {
    return this.removeListener(type, fn);
  }
  removeListener(type: string | symbol, fn: Listener): this {
    const list = this._events.get(type);
    if (!list) return this;
    const next = list.filter((l) => l !== fn && (l as unknown as { listener?: Listener }).listener !== fn);
    if (next.length > 0) this._events.set(type, next);
    else this._events.delete(type);
    return this;
  }
  removeAllListeners(type?: string | symbol): this {
    if (type === undefined) this._events.clear();
    else this._events.delete(type);
    return this;
  }

  emit(type: string | symbol, ...args: unknown[]): boolean {
    const list = this._events.get(type);
    if (!list || list.length === 0) {
      // Node throws an unhandled 'error' event; mirror that so bugs surface loudly (not swallowed).
      if (type === "error") {
        const err = args[0];
        throw err instanceof Error ? err : new Error(`Unhandled 'error' event: ${String(err)}`);
      }
      return false;
    }
    for (const fn of [...list]) fn(...args);
    return true;
  }

  listeners(type: string | symbol): Listener[] {
    return [...(this._events.get(type) ?? [])];
  }
  rawListeners(type: string | symbol): Listener[] {
    return this.listeners(type);
  }
  listenerCount(type: string | symbol): number {
    return this._events.get(type)?.length ?? 0;
  }
  eventNames(): (string | symbol)[] {
    return [...this._events.keys()];
  }
}
EventEmitter.EventEmitter = EventEmitter;

/** `require('events')` returns the EventEmitter constructor itself (with `.EventEmitter`/statics). */
export function createEvents(): unknown {
  const ctor = EventEmitter as unknown as Record<string, unknown>;
  ctor.default = EventEmitter;
  // `events.once(emitter, name)` / `events.on` helpers some bundles use.
  ctor.once = (emitter: EventEmitter, name: string): Promise<unknown[]> =>
    new Promise((resolve, reject) => {
      const ok = (...args: unknown[]): void => {
        emitter.removeListener("error", err);
        resolve(args);
      };
      const err = (e: unknown): void => {
        emitter.removeListener(name, ok);
        reject(e);
      };
      emitter.once(name, ok);
      if (name !== "error") emitter.once("error", err);
    });
  return EventEmitter;
}

// ─── util ────────────────────────────────────────────────────────────────────────────────────────

/** Structural deep-equality mirroring `util.isDeepStrictEqual` (same-type, recursive, NaN-equal). */
export function isDeepStrictEqual(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (typeof a !== typeof b) return false;
  if (typeof a === "number" && typeof b === "number") return Number.isNaN(a) && Number.isNaN(b);
  if (a === null || b === null || typeof a !== "object" || typeof b !== "object") return false;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  const ak = Reflect.ownKeys(a as object);
  const bk = Reflect.ownKeys(b as object);
  if (ak.length !== bk.length) return false;
  for (const k of ak) {
    if (!Object.prototype.hasOwnProperty.call(b as object, k)) return false;
    if (!isDeepStrictEqual((a as Record<PropertyKey, unknown>)[k], (b as Record<PropertyKey, unknown>)[k])) return false;
  }
  return true;
}

/** `util.format` — %s/%d/%j/%% substitution, trailing args appended (the common subset). */
export function format(fmt?: unknown, ...args: unknown[]): string {
  if (typeof fmt !== "string") {
    return [fmt, ...args].map((a) => inspect(a)).join(" ");
  }
  let i = 0;
  let out = fmt.replace(/%[sdjifoO%]/g, (match) => {
    if (match === "%%") return "%";
    if (i >= args.length) return match;
    const a = args[i++];
    switch (match) {
      case "%s":
        return typeof a === "string" ? a : inspect(a);
      case "%d":
      case "%i":
        return String(Number.parseInt(String(a), 10));
      case "%f":
        return String(Number.parseFloat(String(a)));
      case "%j":
        try {
          return JSON.stringify(a);
        } catch {
          return "[Circular]";
        }
      default:
        return inspect(a);
    }
  });
  for (; i < args.length; i++) out += " " + inspect(args[i]);
  return out;
}

/** Minimal `util.inspect` — enough for logging/format; not Node's full formatter. */
export function inspect(value: unknown): string {
  if (typeof value === "string") return value;
  if (typeof value === "function") return `[Function: ${value.name || "anonymous"}]`;
  if (value instanceof Error) return value.stack ?? `${value.name}: ${value.message}`;
  try {
    return JSON.stringify(value) ?? String(value);
  } catch {
    return String(value);
  }
}

/** `util.promisify` — wrap a Node-style `(…args, (err, value) => …)` callback fn into a Promise. */
export function promisify<T = unknown>(fn: (...args: unknown[]) => void): (...args: unknown[]) => Promise<T> {
  return (...args: unknown[]) =>
    new Promise<T>((resolve, reject) => {
      fn(...args, (err: unknown, value: T) => {
        if (err) reject(err);
        else resolve(value);
      });
    });
}

/** `util.inherits` — classic prototype-chaining for pre-class Node code. */
export function inherits(ctor: { prototype: object; super_?: unknown }, superCtor: { prototype: object }): void {
  ctor.super_ = superCtor;
  Object.setPrototypeOf(ctor.prototype, superCtor.prototype);
}

/** `util.deprecate` — return `fn` unchanged (we do not emit process warnings in the webview). */
export function deprecate<F extends (...args: never[]) => unknown>(fn: F): F {
  return fn;
}

export function createUtil(): Record<string, unknown> {
  const mod: Record<string, unknown> = {
    isDeepStrictEqual,
    format,
    inspect,
    promisify,
    inherits,
    deprecate,
    debuglog: () => (): void => {},
    types: {
      isDate: (v: unknown) => v instanceof Date,
      isRegExp: (v: unknown) => v instanceof RegExp,
      isNativeError: (v: unknown) => v instanceof Error,
      isPromise: (v: unknown) => typeof (v as { then?: unknown } | null)?.then === "function",
    },
    TextEncoder: globalThis.TextEncoder,
    TextDecoder: globalThis.TextDecoder,
  };
  mod.default = mod;
  return mod;
}
