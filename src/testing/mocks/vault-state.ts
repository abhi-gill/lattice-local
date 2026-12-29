// Test-only mocks for vault identity, reopen-last and the app-data KV.
import { registerMockCommand } from "../mock-ipc";

// Backed by sessionStorage so a page reload in a test keeps the app-data KV (restart simulation).
const STORE = "lattice-mock-kv:";
const kv = {
  get(k: string): string | undefined {
    try {
      return sessionStorage.getItem(STORE + k) ?? undefined;
    } catch {
      return undefined;
    }
  },
  set(k: string, v: string): void {
    try {
      sessionStorage.setItem(STORE + k, v);
    } catch {
      // storage unavailable (unit tests without a DOM): the KV just does not persist
    }
  },
};
let reopenable: string | null = null;

/** Test hook: make vault_reopen_last return this path (null = nothing to reopen). */
export function setReopenable(path: string | null): void {
  reopenable = path;
}

const KEY_RE = /^[a-z0-9][a-z0-9:_.-]{0,95}$/;

registerMockCommand("vault_info", () => ({ id: "mockvault00000001", name: "mock" }));
registerMockCommand("vault_reopen_last", () => reopenable);
registerMockCommand("app_state_get", (a) => {
  const k = String(a.key);
  if (!KEY_RE.test(k)) throw "invalid argument: key";
  return kv.get(k) ?? null;
});
registerMockCommand("app_state_set", (a) => {
  const k = String(a.key);
  const v = String(a.value);
  if (!KEY_RE.test(k)) throw "invalid argument: key";
  if (new TextEncoder().encode(v).length > 262144) throw "invalid argument: value too large";
  kv.set(k, v);
});
