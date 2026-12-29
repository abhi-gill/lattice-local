// Client-side merge of per-brain ranked rows (D-06: reads may fan out, TS merges over Rust-attributed rows).
// Reciprocal Rank Fusion (k = 60) plus conservative de-duplication that keeps every origin brain visible.
// Pure and total: never throws, never mutates its input, deterministic regardless of Map insertion order.
import type { BrainItem } from "../../ipc/brain-types";

/** RRF constant. */
export const RRF_K = 60;

export interface Origin {
  brainId: string;
  brainName: string;
  /** 1-based rank within that brain's own result list. */
  rank: number;
  id: string;
}

export interface MergedRow {
  key: string;
  primary: BrainItem;
  origins: Origin[];
  score: number;
  stale: boolean;
  degraded: boolean;
}

/** trim, collapse whitespace, lowercase, strip control characters. */
export function normalizeText(s: string | null | undefined): string {
  return String(s ?? "").replace(/[\u0000-\u001f\u007f-\u009f]/g, " ").replace(/\s+/g, " ").trim().toLowerCase();
}

/** Lowercase scheme and host, drop the fragment and one trailing slash. Null when there is no uri. */
export function normalizeUri(uri: string | null | undefined): string | null {
  if (typeof uri !== "string") return null;
  let u = uri.trim();
  if (u === "") return null;
  const hash = u.indexOf("#");
  if (hash >= 0) u = u.slice(0, hash);
  const auth = /^([a-z][a-z0-9+.-]*):\/\/([^/?#]*)(.*)$/i.exec(u);
  if (auth) u = `${auth[1].toLowerCase()}://${auth[2].toLowerCase()}${auth[3]}`;
  else {
    const sch = /^([a-z][a-z0-9+.-]*):(.*)$/i.exec(u);
    if (sch) u = `${sch[1].toLowerCase()}:${sch[2]}`;
  }
  if (u.endsWith("/")) u = u.slice(0, -1);
  return u === "" ? null : u;
}

/** 32-bit FNV-1a, hex. */
export function fnv1a(s: string): string {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, "0");
}

interface Entry {
  item: BrainItem;
  rank: number;
}

function contentKey(item: BrainItem): string | null {
  const title = normalizeText(item.title);
  const snippet = normalizeText(item.snippet);
  if (title === "" && snippet === "") return null;
  return `${title}\u0000${fnv1a(snippet)}`;
}

const cmp = (a: string, b: string): number => (a < b ? -1 : a > b ? 1 : 0);

export function mergeResults(rowsByBrain: Map<string, BrainItem[]>): MergedRow[] {
  const entries: Entry[] = [];
  for (const brainId of [...rowsByBrain.keys()].sort(cmp)) {
    const rows = rowsByBrain.get(brainId) ?? [];
    rows.forEach((raw, i) => {
      if (!raw || typeof raw !== "object") return;
      const item: BrainItem = { ...raw, brainId: raw.brainId || brainId, brainName: raw.brainName ?? "", title: raw.title ?? "", snippet: raw.snippet ?? "", id: String(raw.id ?? "") };
      const rank = Number.isFinite(item.rank) && item.rank >= 1 ? Math.floor(item.rank) : i + 1;
      entries.push({ item, rank });
    });
  }

  // Union-find over entries sharing a normalized uri or a (title, snippet-hash) key.
  const parent = entries.map((_, i) => i);
  const find = (x: number): number => {
    while (parent[x] !== x) {
      parent[x] = parent[parent[x]];
      x = parent[x];
    }
    return x;
  };
  const union = (a: number, b: number): void => {
    const ra = find(a);
    const rb = find(b);
    if (ra !== rb) parent[Math.max(ra, rb)] = Math.min(ra, rb);
  };
  const byUri = new Map<string, number>();
  const byContent = new Map<string, number>();
  entries.forEach((e, i) => {
    const u = normalizeUri(e.item.uri);
    if (u !== null) {
      const seen = byUri.get(u);
      if (seen === undefined) byUri.set(u, i);
      else union(seen, i);
    }
    const c = contentKey(e.item);
    if (c !== null) {
      const seen = byContent.get(c);
      if (seen === undefined) byContent.set(c, i);
      else union(seen, i);
    }
  });

  const groups = new Map<number, Entry[]>();
  entries.forEach((e, i) => {
    const r = find(i);
    const g = groups.get(r);
    if (g) g.push(e);
    else groups.set(r, [e]);
  });

  const merged: MergedRow[] = [];
  for (const group of groups.values()) {
    // Best rank first; ties by brain name then brain id then item id, so the primary is deterministic.
    const ordered = [...group].sort(
      (a, b) => a.rank - b.rank || cmp(a.item.brainName, b.item.brainName) || cmp(a.item.brainId, b.item.brainId) || cmp(a.item.id, b.item.id),
    );
    const seen = new Set<string>();
    const origins: Origin[] = [];
    let score = 0;
    for (const e of ordered) {
      const k = `${e.item.brainId}\u0000${e.item.id}`;
      if (seen.has(k)) continue;
      seen.add(k);
      origins.push({ brainId: e.item.brainId, brainName: e.item.brainName, rank: e.rank, id: e.item.id });
      score += 1 / (RRF_K + e.rank);
    }
    merged.push({
      key: "",
      primary: ordered[0].item,
      origins,
      score,
      stale: group.some((e) => e.item.stale),
      degraded: group.some((e) => e.item.degraded),
    });
  }

  merged.sort((a, b) => b.score - a.score || cmp(a.primary.brainName, b.primary.brainName) || cmp(a.primary.title, b.primary.title) || cmp(a.primary.id, b.primary.id));

  const used = new Map<string, number>();
  for (const row of merged) {
    const base = `${row.primary.brainId}\u0000${row.primary.id}`;
    const n = used.get(base) ?? 0;
    used.set(base, n + 1);
    row.key = n === 0 ? base : `${base}\u0000${n}`;
  }
  return merged;
}
