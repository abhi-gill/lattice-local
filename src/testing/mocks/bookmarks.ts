// Test-only mock of `bookmarks_load` / `bookmarks_save`: an app-private store held in sessionStorage
// (survives a page reload, simulating restart) and deliberately NOT in the in-memory vault.
import { registerMockCommand } from "../mock-ipc";

const KEY = "lattice-mock-bookmarks";
const DEFAULT = '{"items":[]}';
let fallback: string | null = null;

function read(): string | null {
  try {
    return sessionStorage.getItem(KEY);
  } catch {
    return fallback;
  }
}
function write(v: string): void {
  fallback = v;
  try {
    sessionStorage.setItem(KEY, v);
  } catch {
    // storage unavailable: in-memory fallback only
  }
}

const badPath = (p: string): boolean =>
  !p || p.startsWith("/") || p.startsWith("\\") || p.includes("\0") || p.includes(":") || p.split(/[/\\]/).includes("..");

function valid(items: unknown, depth: number, count: { n: number }): boolean {
  if (depth > 8 || !Array.isArray(items)) return false;
  for (const it of items) {
    if (++count.n > 5000 || it === null || typeof it !== "object" || Array.isArray(it)) return false;
    const o = it as Record<string, unknown>;
    if ("title" in o && typeof o.title !== "string") return false;
    if (o.type === "file") {
      if (typeof o.path !== "string" || badPath(o.path)) return false;
    } else if (o.type === "group") {
      if (!valid(o.items, depth + 1, count)) return false;
    } else return false;
  }
  return true;
}

registerMockCommand("bookmarks_load", () => read() ?? DEFAULT);
registerMockCommand("bookmarks_save", (a) => {
  const json = String(a.json);
  let ok = false;
  if (json.length <= 1_048_576) {
    try {
      const v = JSON.parse(json) as unknown;
      ok = v !== null && typeof v === "object" && !Array.isArray(v) && valid((v as { items?: unknown }).items, 1, { n: 0 });
    } catch {
      ok = false;
    }
  }
  if (!ok) throw "invalid argument: invalid bookmarks data";
  write(json);
});
