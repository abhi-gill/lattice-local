// Pure model for the Brains control center: merge the brains configured in Lattice with the brains
// the fleets point at, and parse each read tool's text payload into display data. Parsers are
// lenient and return null when a payload isn't what we expect — the UI then says "unavailable"
// instead of inventing values.
import type { BrainSummary } from "../../ipc/brain-types";
import type { FleetState } from "../../ipc/fleet";

/** How one fleet uses a brain (from the fleet bridge). */
export interface FleetUse {
  fleet: string;
  /** The brain's name in that fleet's config (e.g. `gbrain`). */
  brainName: string;
  required: boolean;
  /** Reachable from the local herd. */
  reachable: boolean;
  mcpConnected: boolean | null;
  /** True when this fleet is a local herd discovered under `$HOME/herd-*`. */
  local: boolean;
}

/** One brain on the Brains screen: configured in Lattice, used by fleets, or both. */
export interface BrainEntry {
  /** Normalized endpoint — the join key. */
  key: string;
  endpoint: string;
  name: string;
  configured: BrainSummary | null;
  fleets: FleetUse[];
}

/** Lowercase scheme + host, drop a trailing slash and any query/fragment. Non-URLs are trimmed. */
export function normalizeEndpoint(raw: string): string {
  const s = raw.trim();
  try {
    const u = new URL(s);
    const path = u.pathname.replace(/\/+$/, "");
    return `${u.protocol}//${u.host.toLowerCase()}${path}`;
  } catch {
    return s.replace(/\/+$/, "");
  }
}

/** True when a configured brain runs locally (stdio process or loopback HTTP/HTTPS endpoint). */
export function isLocalBrain(b: Pick<BrainSummary, "transport" | "endpoint">): boolean {
  return b.transport === "stdio" || isLocalEndpoint(b.endpoint);
}

export function mergeBrains(
  configured: BrainSummary[],
  fleet: FleetState | null,
): BrainEntry[] {
  const byKey = new Map<string, BrainEntry>();
  for (const b of configured) {
    const key = normalizeEndpoint(b.endpoint);
    byKey.set(key, { key, endpoint: b.endpoint, name: b.name, configured: b, fleets: [] });
  }
  for (const f of fleet?.fleets ?? []) {
    if (!f.brain?.url) continue;
    const key = normalizeEndpoint(f.brain.url);
    let e = byKey.get(key);
    if (!e) {
      e = { key, endpoint: f.brain.url, name: f.brain.name || key, configured: null, fleets: [] };
      byKey.set(key, e);
    }
    e.fleets.push({
      fleet: f.name,
      brainName: f.brain.name,
      required: f.brain.required,
      reachable: f.brain.reachable,
      mcpConnected: f.brain.mcpConnected,
      local: Boolean(f.local),
    });
  }
  return [...byKey.values()].sort(
    (a, b) => Number(!!b.configured) - Number(!!a.configured) || a.name.localeCompare(b.name),
  );
}

/** True when `endpoint` targets loopback (`localhost`, `*.localhost`, `127.0.0.1`, `[::1]`). */
export function isLocalEndpoint(endpoint: string): boolean {
  try {
    const u = new URL(endpoint.trim());
    const h = u.hostname.toLowerCase();
    return h === "localhost" || h.endsWith(".localhost") || h === "127.0.0.1" || h === "[::1]";
  } catch {
    return false;
  }
}

/** Why a fleet-only brain can't be added as-is (mirrors the app's network policy), or null. */
export function addBlocker(endpoint: string): string | null {
  try {
    const u = new URL(endpoint);
    const loopback = isLocalEndpoint(endpoint);
    if (u.protocol === "http:" && !loopback) {
      return "Plain http is only allowed for localhost. Serve this brain over https (e.g. `tailscale serve --https`) and add it with “allow private network”.";
    }
    if (u.protocol !== "https:" && u.protocol !== "http:") return "Only http(s) endpoints are supported.";
    return null;
  } catch {
    return "Not a valid URL.";
  }
}

// ---- payload parsers ----

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => typeof v === "object" && v !== null && !Array.isArray(v);
const str = (v: unknown): string | null => (typeof v === "string" ? v : null);
const num = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);

export function parseJson(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

export interface Identity {
  version: string | null;
  engine: string | null;
  pageCount: number | null;
  chunkCount: number | null;
  lastSync: string | null;
  updateAvailable: boolean;
  latestVersion: string | null;
}

export function parseIdentity(text: string): Identity | null {
  const d = parseJson(text);
  if (!isObj(d)) return null;
  return {
    version: str(d.version),
    engine: str(d.engine),
    pageCount: num(d.page_count),
    chunkCount: num(d.chunk_count),
    lastSync: str(d.last_sync_iso),
    updateAvailable: d.update_available === true,
    latestVersion: str(d.latest_version),
  };
}

export interface TypeCount {
  type: string;
  count: number;
}

export interface SchemaStats {
  packIdentity: string | null;
  totalPages: number | null;
  typedPages: number | null;
  coverage: number | null;
  byType: TypeCount[];
  sources: number;
}

export function parseSchemaStats(text: string): SchemaStats | null {
  const d = parseJson(text);
  if (!isObj(d) || !isObj(d.aggregate)) return null;
  const a = d.aggregate;
  const byType = (Array.isArray(a.by_type) ? a.by_type : [])
    .filter(isObj)
    .map((t) => ({ type: str(t.type) ?? "?", count: num(t.count) ?? 0 }))
    .sort((x, y) => y.count - x.count);
  return {
    packIdentity: str(d.pack_identity),
    totalPages: num(a.total_pages),
    typedPages: num(a.typed_pages),
    coverage: num(a.coverage),
    byType,
    sources: Array.isArray(d.per_source) ? d.per_source.length : 0,
  };
}

/** One health dimension: a band (e.g. "ok", "none", "1-9") plus optional detail. */
export interface HealthRow {
  label: string;
  band: string;
  detail: string | null;
  /** ok | warn | bad | unknown — for the status dot. */
  tone: "ok" | "warn" | "bad" | "unknown";
}

export interface BrainHealthBands {
  status: string | null;
  rows: HealthRow[];
}

function tone(band: string): HealthRow["tone"] {
  const b = band.toLowerCase();
  if (b === "ok" || b === "none" || b === "0") return "ok";
  if (b === "critical" || b === "blocked" || b === "high") return "bad";
  if (b === "low" || /^\d/.test(b)) return "warn";
  return "unknown";
}

export function parseBrainHealth(text: string): BrainHealthBands | null {
  const d = parseJson(text);
  if (!isObj(d)) return null;
  const rows: HealthRow[] = [];
  const add = (label: string, v: unknown, detail: (o: Obj) => string | null): void => {
    if (!isObj(v)) return;
    const band = str(v.band);
    if (band) rows.push({ label, band, detail: detail(v), tone: tone(band) });
  };
  add("Write capacity", d.capacity, (o) => (str(o.days) ? `runway ${str(o.days)?.replace(/_/g, " ")}` : null));
  add("Write failures", d.write_failures, (o) => {
    const w = num(o.window_days);
    const blockers = str(o.active_blockers);
    return [w ? `last ${w} days` : null, blockers ? `blockers: ${blockers}` : null].filter(Boolean).join(" · ") || null;
  });
  add("Unsearchable chunks", d.unsearchable, () => null);
  add("Ghost pages", d.ghost_pages, () => null);
  add("Sync blocked", d.sync_blocked, () => null);
  return { status: str(d.status), rows };
}

export interface PageRow {
  slug: string;
  title: string;
  type: string | null;
  updatedAt: string | null;
}

export function parsePages(text: string): PageRow[] | null {
  const d = parseJson(text);
  const arr = Array.isArray(d) ? d : isObj(d) && Array.isArray(d.pages) ? d.pages : null;
  if (!arr) return null;
  return arr.filter(isObj).map((p) => ({
    slug: str(p.slug) ?? "?",
    title: str(p.title) ?? str(p.slug) ?? "?",
    type: str(p.type),
    updatedAt: str(p.updated_at_iso) ?? str(p.updated_at),
  }));
}

/** Ingest-log entries have no fixed schema across versions: keep a timestamp + a one-line summary. */
export interface LogRow {
  at: string | null;
  summary: string;
}

export function parseIngestLog(text: string): LogRow[] | null {
  const d = parseJson(text);
  const arr = Array.isArray(d) ? d : isObj(d) && Array.isArray(d.entries) ? d.entries : null;
  if (!arr) return null;
  return arr.filter(isObj).map((e) => {
    const at = str(e.created_at) ?? str(e.timestamp) ?? str(e.at) ?? str(e.ingested_at);
    const parts = [str(e.source_type) ?? str(e.source), str(e.summary) ?? str(e.title) ?? str(e.slug)].filter(Boolean);
    return { at, summary: parts.join(" — ") || JSON.stringify(e).slice(0, 160) };
  });
}

/** "3m ago" / "2d ago" from an ISO timestamp, relative to `now`. */
export function relTime(iso: string | null, now: number = Date.now()): string {
  if (!iso) return "—";
  const t = Date.parse(iso);
  if (!Number.isFinite(t)) return iso;
  const s = Math.max(0, Math.round((now - t) / 1000));
  if (s < 60) return `${s}s ago`;
  if (s < 3600) return `${Math.round(s / 60)}m ago`;
  if (s < 86400) return `${Math.round(s / 3600)}h ago`;
  return `${Math.round(s / 86400)}d ago`;
}
