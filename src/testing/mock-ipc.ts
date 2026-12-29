// Test-only (never imported by production code). The sole module outside src/ipc that
// touches @tauri-apps/api/mocks. Missing mocks fail loudly.
//
// Verified against node_modules/@tauri-apps/api (2.12.x) core.js + mocks.js:
//  - `new Channel(cb)` registers `cb` through `window.__TAURI_INTERNALS__.transformCallback`
//    (mockIPC's registerCallback -> numeric id) and serializes as the string `__CHANNEL__:<id>`.
//  - Rust-side delivery is `__TAURI_INTERNALS__.runCallback(id, { message, index })` (mockIPC
//    installs `runCallback`); the Channel reorders by `index` and ends with `{ end: true, index }`.
//  - `invoke` -> `__TAURI_INTERNALS__.invoke(cmd, args)`, which mockIPC routes to our handler.
//    With shouldMockEvents, `plugin:event|listen/emit` are handled inside mockIPC.
import { mockIPC } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";

export type MockHandler = (args: Record<string, unknown>) => unknown | Promise<unknown>;

const handlers = new Map<string, MockHandler>();
const channelIndex = new Map<number, number>();

export function registerMockCommand(name: string, handler: MockHandler): void {
  handlers.set(name, handler);
}

/** Real Tauri JSON-serializes args (Channel -> "__CHANNEL__:<id>"); mockIPC passes them raw. Mirror that. */
function serializeArgs(v: unknown): unknown {
  if (v && typeof v === "object") {
    const t = (v as { toJSON?: unknown }).toJSON;
    if (typeof t === "function") return t.call(v);
    if (Array.isArray(v)) return v.map(serializeArgs);
    if (ArrayBuffer.isView(v) || v instanceof ArrayBuffer) return v;
    return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, serializeArgs(x)]));
  }
  return v;
}

export function installMockIpc(): void {
  mockIPC(
    async (cmd, args) => {
      const h = handlers.get(cmd);
      if (!h) throw new Error(`mock: unhandled command ${cmd}`);
      return h(serializeArgs(args ?? {}) as Record<string, unknown>);
    },
    { shouldMockEvents: true },
  );
}

export function emitEvent(name: string, payload?: unknown): Promise<void> {
  return emit(name, payload);
}

interface Internals {
  runCallback(id: number, data: unknown): void;
}

/** Deliver a Rust-side Channel message to the JS Channel identified by its serialized form. */
export function sendChannelMessage(channelArg: unknown, message: unknown): void {
  const m = /^__CHANNEL__:(\d+)$/.exec(String(channelArg));
  if (!m) throw new Error(`mock: not a channel argument: ${String(channelArg)}`);
  const id = Number(m[1]);
  const index = channelIndex.get(id) ?? 0;
  channelIndex.set(id, index + 1);
  const internals = (window as unknown as { __TAURI_INTERNALS__: Internals }).__TAURI_INTERNALS__;
  internals.runCallback(id, { message, index });
}

/** Signal end-of-stream so the JS Channel cleans up its callback. */
export function endChannel(channelArg: unknown): void {
  const m = /^__CHANNEL__:(\d+)$/.exec(String(channelArg));
  if (!m) throw new Error(`mock: not a channel argument: ${String(channelArg)}`);
  const id = Number(m[1]);
  const index = channelIndex.get(id) ?? 0;
  channelIndex.delete(id);
  const internals = (window as unknown as { __TAURI_INTERNALS__: Internals }).__TAURI_INTERNALS__;
  internals.runCallback(id, { end: true, index });
}
