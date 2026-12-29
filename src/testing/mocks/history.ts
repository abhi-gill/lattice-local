// Test-only mock of `history_list` / `history_read` / `history_snapshot`, with the same cadence semantics as
// the Rust store (5 min throttle, dedupe, md/canvas only, 5 MiB cap, 7 day retention). Snapshots the PREVIOUS
// content on `vault_write`. Time comes from `Date.now()` unless overridden via `setMockNow`.
import { registerMockCommand } from "../mock-ipc";
import { memoryVault } from "./vault-basic";
import { sha256 } from "../memory-vault";
import type { HistoryEntry } from "../../ipc/types";

const INTERVAL_MS = 5 * 60 * 1000;
const RETENTION_MS = 7 * 24 * 60 * 60 * 1000;
const MAX_BYTES = 5 * 1024 * 1024;
const MAX_LIST = 200;
const VAULT_ID = "mockvault0000001";

interface Row extends HistoryEntry {
  vault: string;
  path: string;
  text: string;
}

let rows: Row[] = [];
let nextId = 1;
let nowOverride: number | null = null;
let currentVault = VAULT_ID;
const enc = new TextEncoder();

export const mockNow = (): number => nowOverride ?? Date.now();
export function setMockNow(ms: number | null): void {
  nowOverride = ms;
}
export function setMockHistoryVault(id: string): void {
  currentVault = id;
}
export function resetMockHistory(): void {
  rows = [];
  nextId = 1;
  nowOverride = null;
  currentVault = VAULT_ID;
}

const eligible = (p: string): boolean => /\.(md|canvas)$/i.test(p);

function sweep(): void {
  const cutoff = mockNow() - RETENTION_MS;
  rows = rows.filter((r) => r.ts >= cutoff);
}

async function snapshot(path: string, text: string, throttle: boolean): Promise<boolean> {
  const bytes = enc.encode(text);
  if (!eligible(path) || bytes.length > MAX_BYTES) return false;
  const sha = await sha256(bytes);
  const latest = rows.filter((r) => r.vault === currentVault && r.path === path).sort((a, b) => b.ts - a.ts || b.id - a.id)[0];
  if (latest && (latest.sha256 === sha || (throttle && mockNow() - latest.ts < INTERVAL_MS))) return false;
  rows.push({ id: nextId++, ts: mockNow(), size: bytes.length, sha256: sha, vault: currentVault, path, text });
  return true;
}

const badPath = (p: string): boolean => !p || p.startsWith("/") || p.includes("\\") || p.split("/").includes("..");
const check = (p: string): void => {
  if (badPath(p)) throw "path escapes vault";
};

// Wrap vault_write: snapshot the previous content (swallowing any history error) after a successful write.
registerMockCommand("vault_write", async (a) => {
  const path = String(a.path);
  let previous: string | null = null;
  try {
    previous = memoryVault.text(path);
  } catch {
    previous = null;
  }
  const res = await memoryVault.write(path, String(a.text), String(a.baseSha256));
  if (res.wrote && previous !== null) {
    try {
      await snapshot(path, previous, true);
    } catch {
      // history failures never fail a save
    }
  }
  return res;
});

registerMockCommand("history_list", (a): HistoryEntry[] => {
  sweep();
  const path = String(a.path);
  check(path);
  return rows
    .filter((r) => r.vault === currentVault && r.path === path)
    .sort((x, y) => y.ts - x.ts || y.id - x.id)
    .slice(0, MAX_LIST)
    .map(({ id, ts, size, sha256: sha }) => ({ id, ts, size, sha256: sha }));
});

registerMockCommand("history_read", (a) => {
  const row = rows.find((r) => r.id === Number(a.id) && r.vault === currentVault);
  if (!row) throw "invalid argument: snapshot not found";
  return row.text;
});

registerMockCommand("history_snapshot", async (a) => {
  const path = String(a.path);
  check(path);
  return snapshot(path, memoryVault.text(path), false);
});
