// Pure model of the Brains dashboard (LCC-30 step 2): what each section says, how old it is, the trend lines and the
// pages. Nothing here fetches. Rules the page keeps:
//  - a section with no good value says "not read yet", never 0 or an empty list;
//  - a section whose newest read failed shows its last good value, marked with the error and the age of that value;
//  - a route the control center's release lacks says "not available on this control center", never 0;
//  - a trend with no points says so, and a gap in the points is a gap in the line.
import type { DashboardError, DashboardSnapshot, DashPoint, DashSection, ListKind, ListPage, Days } from "./dashboard-types";

/** A section is "stale" when its last good read is older than this (the control center reads every 5 minutes). */
export const STALE_AFTER_S = 15 * 60;

export const SECTION_TITLES: Record<string, string> = {
  overview: "Identity",
  history: "Health history",
  usage_7: "Usage, 7 days",
  usage_28: "Usage, 28 days",
  usage_90: "Usage, 90 days",
  "sec.pages": "Pages",
  "sec.health": "Health",
  "sec.tokens": "Tokens",
  "sec.orphans": "Orphans",
  "sec.lint": "Lint",
  "sec.sources": "Sources",
  "sec.links": "Links",
  "sec.writes": "Write receipts",
  "sec.skills": "Skills",
};

export function sectionTitle(name: string): string {
  if (SECTION_TITLES[name]) return SECTION_TITLES[name];
  const base = name.startsWith("sec.") ? name.slice(4) : name;
  const t = base.replace(/[_-]+/g, " ").trim();
  return t ? t[0].toUpperCase() + t.slice(1) : name;
}

/** `5m ago`-style age of a Unix-seconds time; "not read yet" for none. */
export function ageText(readAt: number | null, now: number): string {
  if (readAt === null || !Number.isFinite(readAt)) return "not read yet";
  const s = Math.max(0, Math.round(now - readAt));
  if (s < 60) return `${s}s ago`;
  if (s < 3600) return `${Math.round(s / 60)}m ago`;
  if (s < 86400) return `${Math.round(s / 3600)}h ago`;
  return `${Math.round(s / 86400)}d ago`;
}

export type Badge = "fresh" | "stale" | "kept" | "error" | "unavailable" | "unread";

export interface Fact {
  label: string;
  value: string;
}

export interface SectionView {
  name: string;
  title: string;
  badge: Badge;
  /** `read 5m ago`, `last good read 2h ago`, or `not read yet`. */
  age: string;
  /** The line under the title: the error, or why there is no value. */
  note: string | null;
  /** Counts and names from the last good value; empty when there is none. */
  facts: Fact[];
}

const NUMBER = new Intl.NumberFormat("en-US", { maximumFractionDigits: 2 });
const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

/** Flatten a value into `label: value` rows (numbers, booleans, names; nested keys joined with a dot), at most `max`. */
export function flatFacts(value: unknown, max = 12): Fact[] {
  const out: Fact[] = [];
  const walk = (v: unknown, path: string, depth: number): void => {
    if (out.length >= max || depth > 3) return;
    if (typeof v === "number" && Number.isFinite(v)) out.push({ label: path, value: NUMBER.format(v) });
    else if (typeof v === "boolean") out.push({ label: path, value: v ? "yes" : "no" });
    else if (typeof v === "string" && v.length > 0) out.push({ label: path, value: v });
    else if (Array.isArray(v)) {
      const names = v.map((x) => (isObj(x) && typeof x.name === "string" ? x.name : typeof x === "string" ? x : null));
      if (v.length > 0 && names.every((n) => n !== null)) out.push({ label: path, value: names.join(", ") });
      else out.push({ label: path, value: `${v.length} item${v.length === 1 ? "" : "s"}` });
    } else if (isObj(v)) {
      for (const [k, x] of Object.entries(v)) walk(x, path ? `${path}.${k}` : k, depth + 1);
    }
  };
  walk(value, "", 0);
  return out.slice(0, max).map((f) => ({ ...f, label: f.label || "value" }));
}

export function sectionView(s: DashSection, now: number): SectionView {
  const title = sectionTitle(s.name);
  const base = { name: s.name, title };
  switch (s.state) {
    case "unread":
      return { ...base, badge: "unread", age: "not read yet", note: s.error ?? "Not read yet.", facts: [] };
    case "unavailable":
      return { ...base, badge: "unavailable", age: "—", note: "Not available on this control center.", facts: [] };
    case "error":
      return { ...base, badge: "error", age: "not read yet", note: s.error ?? "The read failed.", facts: [] };
    default: {
      const facts = flatFacts(s.value);
      if (s.error) {
        return { ...base, badge: "kept", age: `last good read ${ageText(s.read_at, now)}`, note: `The newest read failed: ${s.error}`, facts };
      }
      const old = s.read_at !== null && now - s.read_at > STALE_AFTER_S;
      return {
        ...base,
        badge: old ? "stale" : "fresh",
        age: `read ${ageText(s.read_at, now)}`,
        note: s.state === "partial" ? "Partly read." : null,
        facts,
      };
    }
  }
}

/** Every section of a snapshot, the fixed ones first (the Rust side already orders them). */
export function sectionViews(snap: DashboardSnapshot): SectionView[] {
  return snap.sections.map((s) => sectionView(s, snap.now));
}

// ---- trends ----------------------------------------------------------------------------------------------------

export const CHART_W = 240;
export const CHART_H = 48;

export interface Trend {
  /** `none`: no points in the window (says so, draws nothing). `one`: a single point. */
  kind: "none" | "one" | "line";
  window: Days;
  points: DashPoint[];
  min: number | null;
  max: number | null;
  latest: number | null;
  /** Latest minus the first point in the window. */
  change: number | null;
  /** SVG path segments: a gap (no point for more than `gapAfter` seconds) starts a new segment. */
  paths: string[];
  /** The points as `[x, y]` for markers. */
  coords: Array<[number, number]>;
  /** A gap shown as such, e.g. "2 gaps: the app was not running". */
  gaps: number;
}

/** Points inside the window, oldest first, finite only. */
export function inWindow(points: DashPoint[], days: Days, now: number): DashPoint[] {
  const since = now - days * 86400;
  return points
    .filter((p) => Number.isFinite(p.value) && Number.isFinite(p.ts) && p.ts >= since && p.ts <= now + 3600)
    .sort((a, b) => a.ts - b.ts);
}

export function buildTrend(all: DashPoint[], days: Days, now: number): Trend {
  const points = inWindow(all, days, now);
  const empty: Trend = { kind: "none", window: days, points, min: null, max: null, latest: null, change: null, paths: [], coords: [], gaps: 0 };
  if (points.length === 0) return empty;
  const values = points.map((p) => p.value);
  const min = Math.min(...values);
  const max = Math.max(...values);
  const span = max - min || 1;
  const t0 = now - days * 86400;
  const x = (ts: number) => ((ts - t0) / (days * 86400)) * CHART_W;
  const y = (v: number) => (max === min ? CHART_H / 2 : CHART_H - ((v - min) / span) * (CHART_H - 4) - 2);
  const coords = points.map((p): [number, number] => [round(x(p.ts)), round(y(p.value))]);
  // a gap: more than 3 median steps (and at least 3 h) between neighbours
  const steps = points.slice(1).map((p, i) => p.ts - points[i].ts).sort((a, b) => a - b);
  const median = steps.length ? steps[Math.floor(steps.length / 2)] : 0;
  const gapAfter = Math.max(3 * median, 3 * 3600);
  const paths: string[] = [];
  let seg: string[] = [];
  let gaps = 0;
  coords.forEach((c, i) => {
    if (i > 0 && points[i].ts - points[i - 1].ts > gapAfter) {
      if (seg.length > 1) paths.push(seg.join(" "));
      seg = [];
      gaps++;
    }
    seg.push(`${seg.length === 0 ? "M" : "L"}${c[0]} ${c[1]}`);
  });
  if (seg.length > 1) paths.push(seg.join(" "));
  const latest = points[points.length - 1].value;
  return {
    kind: points.length === 1 ? "one" : "line",
    window: days,
    points,
    min,
    max,
    latest,
    change: points.length > 1 ? round(latest - points[0].value) : null,
    paths,
    coords,
    gaps,
  };
}

function round(n: number): number {
  return Math.round(n * 100) / 100;
}

export function trendSummary(t: Trend): string {
  if (t.kind === "none") return "No points in this window yet.";
  if (t.kind === "one") return `One point so far: ${NUMBER.format(t.latest!)}.`;
  const ch = t.change! > 0 ? `up ${NUMBER.format(t.change!)}` : t.change! < 0 ? `down ${NUMBER.format(-t.change!)}` : "no change";
  const gap = t.gaps ? `, ${t.gaps} gap${t.gaps === 1 ? "" : "s"} (no readings)` : "";
  return `Now ${NUMBER.format(t.latest!)}, ${ch} over ${t.window} days; range ${NUMBER.format(t.min!)} to ${NUMBER.format(t.max!)}${gap}.`;
}

// ---- usage ------------------------------------------------------------------------------------------------------

export interface UsageRow {
  name: string;
  kind: string;
  calls: string;
  reads: string;
  errors: string;
  lastUsed: string;
  flag: string | null;
}

export interface UsageView {
  totals: Fact[];
  rows: UsageRow[];
}

/** The usage section's last good value as table rows; null when there is no value to show. */
export function usageView(s: DashSection): UsageView | null {
  if (!isObj(s.value) || (s.state !== "ok" && s.state !== "partial")) return null;
  const totals = isObj(s.value.totals) ? flatFacts({ calls: s.value.totals.calls, reads: s.value.totals.reads, errors: s.value.totals.errors }) : [];
  const toks = Array.isArray(s.value.tokens) ? s.value.tokens : [];
  const num = (v: unknown) => (typeof v === "number" && Number.isFinite(v) ? NUMBER.format(v) : "—");
  const rows = toks.filter(isObj).map((t) => ({
    name: typeof t.label === "string" && t.label ? t.label : typeof t.token_name === "string" && t.token_name ? t.token_name : "(no name)",
    kind: typeof t.kind === "string" ? t.kind : "",
    calls: num(t.calls),
    reads: num(t.reads),
    errors: num(t.errors),
    lastUsed: typeof t.last_used === "string" ? t.last_used.slice(0, 10) : "—",
    flag: typeof t.flag === "string" ? t.flag : null,
  }));
  return { totals, rows };
}

// ---- lists -------------------------------------------------------------------------------------------------------

export function pageLabel(p: ListPage): string {
  if (p.rows.length === 0) return p.offset === 0 ? "No rows." : "No more rows.";
  const from = p.offset + 1;
  const to = p.offset + p.rows.length;
  return p.total !== null ? `${from}–${to} of ${p.total}` : `${from}–${to}`;
}

/** The offset of the previous page, or null on the first. */
export function prevOffset(p: ListPage): number | null {
  return p.offset <= 0 ? null : Math.max(0, p.offset - p.limit);
}

export const LIST_TITLES: Record<ListKind, string> = {
  pages: "Pages",
  links: "Links",
  timeline: "Timeline",
  tags: "Tags",
  facts: "Facts",
  fact_entities: "Fact entities",
};

/** One row as `key: value` text for display (every value is text, never HTML). */
export function rowText(r: ListPage["rows"][number]): Fact[] {
  return Object.entries(r)
    .slice(0, 8)
    .map(([k, v]) => ({ label: k, value: Array.isArray(v) ? v.join(", ") : String(v) }));
}

// ---- errors and motion ---------------------------------------------------------------------------------------------

/** The fixed reason codes and messages: a copy of the Rust table (`brain-client` `cc_client::REASONS`), pinned to it by
 * `fixtures/dashboard/reason-codes.json`, which a Rust test and a test here both read. */
export const REASON_TEXT: Record<string, string> = {
  not_configured: "No control center is set for this brain.",
  no_password: "No control-center password is saved for this brain.",
  bad_password: "The control center refused the saved password. Set it again.",
  rate_limited: "The control center is limiting logins. Try again later.",
  session_refused: "The control center refused this session after a new login.",
  forbidden: "The control center refused this login for that page.",
  route_missing: "Not available on this control center.",
  server_error: "The control center reported an error.",
  server_not_set_up: "The control center has no password set yet.",
  timeout: "The control center did not answer in time.",
  unreachable: "The control center is unreachable.",
  tls: "The control center's certificate or TLS handshake was refused.",
  malformed: "The control center's answer was not understood.",
  too_large: "The control center's answer is too large.",
  blocked: "The request was not sent.",
  bad_input: "That value is not accepted.",
  storage_error: "The dashboard cache could not be read or written.",
};

export function describeError(e: unknown): string {
  const code = isObj(e) && typeof e.code === "string" ? e.code : "";
  return REASON_TEXT[code] ?? "The read failed.";
}

export function asDashboardError(e: unknown): DashboardError {
  return isObj(e) && typeof e.code === "string" ? { code: e.code } : { code: "unknown" };
}

/** Whether charts may animate: false under `prefers-reduced-motion: reduce`, and when it cannot be asked. */
export function motionAllowed(
  win: { matchMedia?: (query: string) => { matches: boolean } } | undefined = typeof window === "undefined" ? undefined : window,
): boolean {
  try {
    return !!win && typeof win.matchMedia === "function" && !win.matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

// ---- Control Center view extractors -----------------------------------------------------------------
// Pure, lenient readers over the cached DashboardSnapshot sections (`overview`, `sec.*`, `usage_*`).
// Never invent numbers: missing or unread values return null / empty arrays so the UI says so honestly.

export type DashTab = "pages" | "health" | "tokens" | "usage" | "sections";

const numVal = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);
const strVal = (v: unknown): string | null => (typeof v === "string" && v.length > 0 ? v : null);
const secOf = (snap: DashboardSnapshot, name: string): DashSection | null => snap.sections.find((s) => s.name === name) ?? null;
const secOk = (s: DashSection | null): boolean => !!s && (s.state === "ok" || s.state === "partial") && s.value !== null;

export interface OverviewMeta {
  tokenName: string | null;
  status: string | null;
  readAt: number | null;
  tookMs: number | null;
  showingLastGood: boolean;
  stale: boolean;
}

export function extractOverviewMeta(snap: DashboardSnapshot): OverviewMeta {
  const s = secOf(snap, "overview");
  const v = s && isObj(s.value) ? s.value : null;
  const id = v && isObj(v.identity) ? v.identity : null;
  const sn = v && isObj(v.snapshot) ? v.snapshot : null;
  return {
    tokenName: id ? strVal(id.token_name) : null,
    status: sn ? strVal(sn.status) : s?.state ?? null,
    readAt: s?.read_at ?? null,
    tookMs: sn ? numVal(sn.took_ms) : null,
    showingLastGood: sn?.showing_last_good === true || !!s?.error,
    stale: sn?.stale === true || (s?.read_at != null && snap.now - s.read_at > STALE_AFTER_S),
  };
}

export interface KpiTile {
  id: string;
  label: string;
  value: string;
  sub: string | null;
  tone: "ok" | "warn" | "error" | "muted";
  tab: DashTab;
}

export function extractKpiTiles(snap: DashboardSnapshot): KpiTile[] {
  const tileFrom = (
    id: string,
    label: string,
    secName: string,
    tab: DashTab,
    formatValue?: (val: Record<string, unknown>, s: DashSection) => string | null,
    toneFn?: (val: Record<string, unknown>, s: DashSection) => KpiTile["tone"],
  ): KpiTile => {
    const s = secOf(snap, secName);
    if (!s || s.state === "unread") return { id, label, value: "—", sub: "not read yet", tone: "muted", tab };
    if (s.state === "unavailable") return { id, label, value: "n/a", sub: "unavailable", tone: "muted", tab };
    if (s.state === "error" || !isObj(s.value)) return { id, label, value: "error", sub: s.error ?? "read failed", tone: "error", tab };
    const custom = formatValue ? formatValue(s.value, s) : null;
    const count = numVal(s.value.count);
    const value = custom ?? (count !== null ? NUMBER.format(count) : "—");
    const sub = s.error ? `stale (${ageText(s.read_at, snap.now)})` : null;
    const tone: KpiTile["tone"] = s.error ? "warn" : toneFn ? toneFn(s.value, s) : "ok";
    return { id, label, value, sub, tone, tab };
  };

  const healthSec = secOf(snap, "sec.health");
  const healthData = healthSec && isObj(healthSec.value) && isObj(healthSec.value.data) ? healthSec.value.data : null;

  const tiles: KpiTile[] = [
    tileFrom("pages", "pages", "sec.pages", "pages"),
    tileFrom("links", "links", "sec.links", "pages"),
    tileFrom("tags", "tags", "sec.tags", "pages"),
    tileFrom("timeline", "timeline entries", "sec.timeline", "pages"),
    tileFrom("facts", "facts", "sec.facts", "pages"),
    tileFrom(
      "score",
      "brain score (0–100)",
      "sec.health",
      "health",
      (v) => {
        const d = isObj(v.data) ? v.data : null;
        const sc = d ? numVal(d.brain_score) : numVal(v.count);
        return sc !== null ? NUMBER.format(sc) : null;
      },
      (v) => {
        const d = isObj(v.data) ? v.data : null;
        const sc = d ? numVal(d.brain_score) : null;
        if (sc === null) return "ok";
        return sc >= 80 ? "ok" : sc >= 50 ? "warn" : "error";
      },
    ),
    tileFrom(
      "orphans",
      "orphans",
      "sec.orphans",
      "health",
      (v) => {
        const d = isObj(v.data) ? v.data : null;
        const n = numVal(v.count) ?? (d ? numVal(d.total_orphans) : null);
        return n !== null ? NUMBER.format(n) : null;
      },
      (v) => {
        const d = isObj(v.data) ? v.data : null;
        const n = numVal(v.count) ?? (d ? numVal(d.total_orphans) : 0) ?? 0;
        return n > 0 ? "warn" : "ok";
      },
    ),
  ];

  if (healthData && numVal(healthData.embed_coverage) !== null) {
    const cov = numVal(healthData.embed_coverage)!;
    tiles.push({
      id: "embed",
      label: "embed coverage",
      value: `${Math.round(cov * 1000) / 10}%`,
      sub: healthSec?.error ? `stale (${ageText(healthSec.read_at, snap.now)})` : null,
      tone: cov >= 0.95 ? "ok" : "warn",
      tab: "health",
    });
  }

  tiles.push(
    tileFrom("tokens", "tokens", "sec.tokens", "tokens", (v) => {
      const n = numVal(v.count);
      return n !== null ? `${NUMBER.format(n)} active` : null;
    }),
    tileFrom("skills", "skills", "sec.skills", "health"),
  );

  return tiles;
}

export interface PagesBreakdown {
  byType: Array<{ type: string; count: number; pct: number }>;
  totalByType: number;
  counts: {
    pages: number | null;
    chunks: number | null;
    embedded: number | null;
    links: number | null;
    tags: number | null;
    timeline: number | null;
  };
}

export function extractPagesBreakdown(snap: DashboardSnapshot): PagesBreakdown | null {
  const s = secOf(snap, "sec.pages");
  if (!secOk(s) || !isObj(s!.value)) return null;
  const d = isObj(s!.value.data) ? s!.value.data : s!.value;
  const rawByType = isObj(d.by_type) ? d.by_type : {};
  const entries = Object.entries(rawByType)
    .map(([type, v]) => ({ type, count: numVal(v) ?? 0 }))
    .filter((x) => x.count > 0)
    .sort((a, b) => b.count - a.count || a.type.localeCompare(b.type));
  const totalByType = entries.reduce((a, x) => a + x.count, 0);
  const c = isObj(d.counts) ? d.counts : {};
  return {
    byType: entries.map((x) => ({
      ...x,
      pct: totalByType ? Math.round((1000 * x.count) / totalByType) / 10 : 0,
    })),
    totalByType,
    counts: {
      pages: numVal(c.page_count) ?? numVal(s!.value.count),
      chunks: numVal(c.chunk_count),
      embedded: numVal(c.embedded_count),
      links: numVal(c.link_count),
      tags: numVal(c.tag_count),
      timeline: numVal(c.timeline_entry_count),
    },
  };
}

export interface ScoreComponent {
  name: string;
  score: number;
  max: number;
}

export interface HealthDetail {
  brainScore: number | null;
  embedCoverage: number | null;
  missingEmbeddings: number | null;
  stalePages: number | null;
  orphanPages: number | null;
  linkablePageCount: number | null;
  entityPageCount: number | null;
  deadLinks: number | null;
  linkCoverage: number | null;
  timelineCoverage: number | null;
  components: ScoreComponent[];
  mostConnected: Array<{ slug: string | null; links: number }>;
}

export function extractHealthDetail(snap: DashboardSnapshot): HealthDetail | null {
  const s = secOf(snap, "sec.health");
  if (!secOk(s) || !isObj(s!.value)) return null;
  const d = isObj(s!.value.data) ? s!.value.data : s!.value;
  const comps = (Array.isArray(d.components) ? d.components : [])
    .filter(isObj)
    .map((c) => ({ name: strVal(c.name) ?? "?", score: numVal(c.score) ?? 0, max: numVal(c.max) ?? 100 }))
    .filter((c) => c.max > 0);
  const mc = (Array.isArray(d.most_connected) ? d.most_connected : [])
    .filter(isObj)
    .map((x) => ({ slug: strVal(x.slug), links: numVal(x.links) ?? 0 }))
    .filter((x) => x.links > 0);
  return {
    brainScore: numVal(d.brain_score) ?? numVal(s!.value.count),
    embedCoverage: numVal(d.embed_coverage),
    missingEmbeddings: numVal(d.missing_embeddings),
    stalePages: numVal(d.stale_pages),
    orphanPages: numVal(d.orphan_pages),
    linkablePageCount: numVal(d.linkable_page_count),
    entityPageCount: numVal(d.entity_page_count),
    deadLinks: numVal(d.dead_links),
    linkCoverage: numVal(d.link_coverage),
    timelineCoverage: numVal(d.timeline_coverage),
    components: comps,
    mostConnected: mc,
  };
}

export interface TokenRow {
  name: string;
  status: string;
  lastUsed: string;
}

export function extractTokens(snap: DashboardSnapshot): { active: number; rows: TokenRow[] } | null {
  const s = secOf(snap, "sec.tokens");
  if (!secOk(s) || !isObj(s!.value)) return null;
  const arr = Array.isArray(s!.value.data) ? s!.value.data : [];
  const rows = arr.filter(isObj).map((t) => ({
    name: strVal(t.name) ?? "(no name)",
    status: strVal(t.status) ?? "active",
    lastUsed: strVal(t.last_used) ?? "—",
  }));
  const active = numVal(s!.value.count) ?? rows.filter((r) => r.status.toLowerCase() === "active").length;
  return { active, rows };
}

export interface LintSummary {
  ok: boolean | null;
  errors: number;
  warnings: number;
  warningsByType: Array<{ type: string; count: number }>;
}

export function extractLintSummary(snap: DashboardSnapshot): LintSummary | null {
  const s = secOf(snap, "sec.lint");
  if (!secOk(s) || !isObj(s!.value)) return null;
  const d = isObj(s!.value.data) ? s!.value.data : s!.value;
  const errs = Array.isArray(d.errors) ? d.errors : [];
  const warns = Array.isArray(d.warnings) ? d.warnings : [];
  const counts = new Map<string, number>();
  for (const w of warns) {
    const t = isObj(w) ? (strVal(w.type) ?? strVal(w.rule) ?? "warning") : "warning";
    counts.set(t, (counts.get(t) ?? 0) + 1);
  }
  const warningsByType = [...counts.entries()]
    .map(([type, count]) => ({ type, count }))
    .sort((a, b) => b.count - a.count || a.type.localeCompare(b.type));
  return {
    ok: typeof d.ok === "boolean" ? d.ok : errs.length === 0,
    errors: errs.length,
    warnings: warns.length,
    warningsByType,
  };
}

export interface SourceItem {
  name: string;
  pageCount: number | null;
  federated: boolean;
}

export function extractSources(snap: DashboardSnapshot): SourceItem[] {
  const s = secOf(snap, "sec.sources");
  if (!secOk(s) || !isObj(s!.value)) return [];
  const d = isObj(s!.value.data) ? s!.value.data : s!.value;
  const arr = Array.isArray(d.sources) ? d.sources : [];
  return arr.filter(isObj).map((x) => ({
    name: strVal(x.name) ?? strVal(x.id) ?? "?",
    pageCount: numVal(x.page_count),
    federated: x.federated === true,
  }));
}

export interface DashboardImprovement {
  weight: number;
  title: string;
  why: string;
  tab: DashTab;
  tabLabel: string;
}

export function extractDashboardImprovements(snap: DashboardSnapshot): DashboardImprovement[] {
  const out: DashboardImprovement[] = [];
  const add = (weight: number, title: string, why: string, tab: DashTab, tabLabel: string): void => {
    out.push({ weight, title, why, tab, tabLabel });
  };
  const h = extractHealthDetail(snap);
  if (h) {
    const weak = [...h.components].filter((c) => c.score < c.max).sort((a, b) => b.max - b.score - (a.max - a.score));
    if (weak.length) {
      const w = weak[0];
      add(
        w.max - w.score,
        `Brain score: ${w.name} is the weakest part`,
        `${w.score} of ${w.max} points${h.brainScore !== null ? ` (brain score ${h.brainScore}/100)` : ""}.`,
        "health",
        "Health",
      );
    }
    if ((h.missingEmbeddings ?? 0) > 0) {
      add(9, "Pages without embeddings", `${NUMBER.format(h.missingEmbeddings!)} chunks have no embedding, so search cannot find them.`, "health", "Health");
    }
    if ((h.deadLinks ?? 0) > 0) {
      add(6, "Dead links", `${NUMBER.format(h.deadLinks!)} links point at pages that no longer exist.`, "pages", "Lists");
    }
    if ((h.orphanPages ?? 0) > 0) {
      const ofTxt = h.linkablePageCount ? ` of ${NUMBER.format(h.linkablePageCount)} linkable pages` : " pages";
      add(4, "Orphan pages", `${NUMBER.format(h.orphanPages!)}${ofTxt} have no link in or out.`, "health", "Health");
    }
    if ((h.stalePages ?? 0) > 0) {
      add(2, "Stale pages", `${NUMBER.format(h.stalePages!)} pages are marked stale.`, "pages", "Pages");
    }
    if (h.timelineCoverage !== null && h.timelineCoverage < 0.8 && h.entityPageCount) {
      const pct = Math.round(h.timelineCoverage * 100);
      add(5 * (1 - h.timelineCoverage), "Low entity timeline coverage", `Only ${pct}% of ${h.entityPageCount} entity pages have timeline entries.`, "health", "Health");
    }
    if (h.linkCoverage !== null && h.linkCoverage < 0.8 && h.entityPageCount) {
      const pct = Math.round(h.linkCoverage * 100);
      add(4 * (1 - h.linkCoverage), "Low entity link coverage", `Only ${pct}% of ${h.entityPageCount} entity pages are linked.`, "health", "Health");
    }
  }

  const lint = extractLintSummary(snap);
  if (lint) {
    if (lint.errors > 0) add(8, "Schema lint errors", `${lint.errors} schema error${lint.errors === 1 ? "" : "s"} reported.`, "health", "Health");
    else if (lint.warnings > 0) add(2, "Schema lint warnings", `${lint.warnings} schema warning${lint.warnings === 1 ? "" : "s"} across ${lint.warningsByType.length} page type${lint.warningsByType.length === 1 ? "" : "s"}.`, "health", "Health");
  }

  const failedSections = snap.sections.filter((s) => s.state === "error" || (s.error && s.state !== "unavailable"));
  if (failedSections.length > 0) {
    add(
      1.5,
      `${failedSections.length} control-center section${failedSections.length === 1 ? "" : "s"} had read errors`,
      failedSections.map((s) => sectionTitle(s.name)).join(", ") + ".",
      "sections",
      "All Sections",
    );
  }

  return out.sort((a, b) => b.weight - a.weight);
}

export function fmtDashTs(ts: string): string {
  if (!ts || ts === "never" || ts === "—") return ts || "—";
  return ts.replace("T", " ").replace(/\.\d+Z?$/, "").replace(/Z$/, "");
}

export function listColumns(kind: ListKind, rows: ListPage["rows"]): string[] {
  const preferred: Record<ListKind, string[]> = {
    pages: ["slug", "title", "type", "tags", "updated_at"],
    links: ["from", "type", "to", "source", "context"],
    timeline: ["date", "slug", "summary", "source"],
    tags: ["tag", "slug"],
    facts: ["entity", "fact", "text", "provenance", "source_id"],
    fact_entities: ["entity", "facts", "by_kind"],
  };
  const present = new Set<string>();
  for (const r of rows.slice(0, 10)) for (const k of Object.keys(r)) present.add(k);
  const cols = preferred[kind].filter((k) => present.has(k));
  for (const k of present) {
    if (!cols.includes(k) && cols.length < 6) cols.push(k);
  }
  return cols;
}
