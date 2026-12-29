import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  ageText,
  buildTrend,
  describeError,
  flatFacts,
  inWindow,
  motionAllowed,
  REASON_TEXT,
  pageLabel,
  prevOffset,
  sectionTitle,
  sectionView,
  sectionViews,
  STALE_AFTER_S,
  trendSummary,
  usageView,
} from "./dashboard-model";
import type { DashboardSnapshot, DashPoint, DashSection, ListPage } from "./dashboard-types";

const fx2 = (n: string) => JSON.parse(readFileSync(join(__dirname, "../../../../fixtures/dashboard", n), "utf8"));
const snap: DashboardSnapshot = fx2("snapshot.json");
const points: DashPoint[] = fx2("history-brain_score.json");
const NOW = snap.now;
const day = 86400;
const sec = (over: Partial<DashSection>): DashSection => ({ name: "sec.pages", state: "ok", read_at: NOW - 60, value: { count: 3 }, error: null, ...over });

describe("ageText", () => {
  it("says how old, and 'not read yet' for none", () => {
    expect(ageText(null, NOW)).toBe("not read yet");
    expect(ageText(NOW - 5, NOW)).toBe("5s ago");
    expect(ageText(NOW - 300, NOW)).toBe("5m ago");
    expect(ageText(NOW - 7200, NOW)).toBe("2h ago");
    expect(ageText(NOW - 3 * day, NOW)).toBe("3d ago");
    expect(ageText(NOW + 10, NOW)).toBe("0s ago");
    expect(ageText(Number.NaN, NOW)).toBe("not read yet");
  });
});

describe("sectionView", () => {
  it("a good read is fresh with its age and counts", () => {
    const v = sectionView(sec({}), NOW);
    expect(v.badge).toBe("fresh");
    expect(v.age).toBe("read 1m ago");
    expect(v.note).toBeNull();
    expect(v.facts).toEqual([{ label: "count", value: "3" }]);
  });

  it("an old good read is stale", () => {
    expect(sectionView(sec({ read_at: NOW - STALE_AFTER_S - 1 }), NOW).badge).toBe("stale");
    expect(sectionView(sec({ read_at: NOW - STALE_AFTER_S }), NOW).badge).toBe("fresh");
  });

  it("a failed newest read keeps the last good value with an error mark and that value's age, never 0", () => {
    const v = sectionView(sec({ read_at: NOW - 5400, value: { count: 4 }, error: "the control center failed (HTTP 503)" }), NOW);
    expect(v.badge).toBe("kept");
    expect(v.age).toBe("last good read 2h ago");
    expect(v.note).toBe("The newest read failed: the control center failed (HTTP 503)");
    expect(v.facts).toEqual([{ label: "count", value: "4" }]);
  });

  it("never read is 'not read yet' with no facts", () => {
    for (const state of ["unread", "error"] as const) {
      const v = sectionView(sec({ state, read_at: null, value: null, error: state === "error" ? "timed out" : null }), NOW);
      expect(v.facts).toEqual([]);
      expect(v.age).toBe("not read yet");
      expect(v.badge).toBe(state);
    }
    expect(sectionView(sec({ state: "error", read_at: null, value: null, error: "timed out" }), NOW).note).toBe("timed out");
  });

  it("a route this release lacks is 'not available on this control center', never a number", () => {
    const v = sectionView(sec({ name: "usage_28", state: "unavailable", read_at: null, value: null }), NOW);
    expect(v.badge).toBe("unavailable");
    expect(v.note).toBe("Not available on this control center.");
    expect(v.facts).toEqual([]);
    expect(JSON.stringify(v)).not.toMatch(/\b0\b/);
  });

  it("a partial read says so", () => {
    expect(sectionView(sec({ state: "partial" }), NOW).note).toBe("Partly read.");
  });

  it("the fixture snapshot gives one view per section in order", () => {
    const vs = sectionViews(snap);
    expect(vs.map((v) => v.name)).toEqual(snap.sections.map((s) => s.name));
    const by = Object.fromEntries(vs.map((v) => [v.name, v.badge]));
    expect(by).toMatchObject({
      overview: "fresh",
      "usage_28": "unavailable",
      "usage_90": "error",
      "sec.health": "stale",
      "sec.orphans": "kept",
      "sec.lint": "error",
      "sec.sources": "unread",
    });
  });
});

describe("titles and facts", () => {
  it("names the sections", () => {
    expect(sectionTitle("sec.pages")).toBe("Pages");
    expect(sectionTitle("usage_90")).toBe("Usage, 90 days");
    expect(sectionTitle("sec.some_new-thing")).toBe("Some new thing");
  });

  it("flattens numbers, booleans and names, and says how many for other lists", () => {
    expect(flatFacts({ count: 120, ok: true, by_type: { project: 40 }, tokens: [{ name: "asks" }, { name: "b" }], rows: [{ x: 1 }, { x: 2 }] })).toEqual([
      { label: "count", value: "120" },
      { label: "ok", value: "yes" },
      { label: "by_type.project", value: "40" },
      { label: "tokens", value: "asks, b" },
      { label: "rows", value: "2 items" },
    ]);
    expect(flatFacts(null)).toEqual([]);
    expect(flatFacts({ a: Number.NaN })).toEqual([]);
    expect(flatFacts({ a: 1, b: 2, c: 3 }, 2)).toHaveLength(2);
  });

  it("keeps markup as text (the page renders it as text)", () => {
    expect(flatFacts({ name: "<img src=x onerror=alert(1)>" })[0].value).toBe("<img src=x onerror=alert(1)>");
  });
});

describe("trends", () => {
  it("windows 7, 28 and 90 days over the fixture", () => {
    const t90 = buildTrend(points, 90, NOW);
    const t28 = buildTrend(points, 28, NOW);
    const t7 = buildTrend(points, 7, NOW);
    expect(t90.points).toHaveLength(10);
    expect(t28.points).toHaveLength(7);
    expect(t7.points).toHaveLength(4);
    expect(t90).toMatchObject({ kind: "line", latest: 88, min: 60, max: 88, change: 28 });
    expect(t7).toMatchObject({ latest: 88, min: 82, max: 88, change: 6 });
    expect(trendSummary(t7)).toBe("Now 88, up 6 over 7 days; range 82 to 88.");
  });

  it("no points is 'no points yet', not a flat line at zero", () => {
    const t = buildTrend([], 28, NOW);
    expect(t).toMatchObject({ kind: "none", latest: null, min: null, paths: [], coords: [] });
    expect(trendSummary(t)).toBe("No points in this window yet.");
    // points that are all older than the window
    expect(buildTrend([{ ts: NOW - 40 * day, value: 5 }], 28, NOW).kind).toBe("none");
  });

  it("one point is one point", () => {
    const t = buildTrend([{ ts: NOW - day, value: 71 }], 7, NOW);
    expect(t.kind).toBe("one");
    expect(t.change).toBeNull();
    expect(t.paths).toEqual([]);
    expect(trendSummary(t)).toBe("One point so far: 71.");
  });

  it("a gap in the readings is a gap in the line", () => {
    const p: DashPoint[] = [
      { ts: NOW - 6 * day, value: 80 },
      { ts: NOW - 5.9 * day, value: 81 },
      { ts: NOW - 5.8 * day, value: 82 },
      { ts: NOW - 1 * day, value: 85 },
      { ts: NOW - 0.9 * day, value: 86 },
    ];
    const t = buildTrend(p, 7, NOW);
    expect(t.gaps).toBe(1);
    expect(t.paths).toHaveLength(2);
    expect(trendSummary(t)).toContain("1 gap (no readings)");
    // a steady series has none
    const steady = Array.from({ length: 7 }, (_, i) => ({ ts: NOW - (6 - i) * day, value: 50 + i }));
    expect(buildTrend(steady, 7, NOW).gaps).toBe(0);
  });

  it("a flat series draws in the middle and ignores non-finite and future points", () => {
    const flat = [{ ts: NOW - day, value: 5 }, { ts: NOW - 2 * day, value: 5 }, { ts: NOW - 3 * day, value: Number.NaN }, { ts: NOW + 5 * day, value: 9 }];
    const t = buildTrend(flat, 7, NOW);
    expect(t.points).toHaveLength(2);
    expect(new Set(t.coords.map((c) => c[1]))).toEqual(new Set([24]));
    expect(inWindow(flat, 7, NOW).map((p) => p.ts)).toEqual([NOW - 2 * day, NOW - day]);
  });

  it("coordinates stay inside the chart", () => {
    for (const w of [7, 28, 90] as const) {
      for (const [x, y] of buildTrend(points, w, NOW).coords) {
        expect(x).toBeGreaterThanOrEqual(0);
        expect(x).toBeLessThanOrEqual(240);
        expect(y).toBeGreaterThanOrEqual(0);
        expect(y).toBeLessThanOrEqual(48);
      }
    }
  });
});

describe("usage", () => {
  it("rows from the last good value", () => {
    const u = usageView(snap.sections.find((s) => s.name === "usage_7")!)!;
    expect(u.totals).toEqual([
      { label: "calls", value: "210" },
      { label: "reads", value: "190" },
      { label: "errors", value: "1" },
    ]);
    expect(u.rows[0]).toEqual({ name: "asks", kind: "service", calls: "150", reads: "140", errors: "0", lastUsed: "2026-11-22", flag: null });
    expect(u.rows[1].flag).toBe("new");
  });

  it("no value, no table", () => {
    for (const n of ["usage_28", "usage_90"]) expect(usageView(snap.sections.find((s) => s.name === n)!)).toBeNull();
  });

  it("a missing number is a dash, not 0", () => {
    const u = usageView(sec({ name: "usage_7", value: { totals: {}, tokens: [{ token_name: "t" }] } }))!;
    expect(u.rows[0]).toMatchObject({ calls: "—", reads: "—", errors: "—", lastUsed: "—" });
  });
});

describe("lists", () => {
  const page = (over: Partial<ListPage>): ListPage => ({ kind: "pages", rows: [{ a: 1 }], offset: 0, limit: 50, total: 120, next_offset: 50, brain_wide: true, db_error: false, ...over });
  it("labels and pages", () => {
    expect(pageLabel(page({}))).toBe("1–1 of 120");
    expect(pageLabel(page({ rows: [], offset: 0 }))).toBe("No rows.");
    expect(pageLabel(page({ rows: [], offset: 100 }))).toBe("No more rows.");
    expect(pageLabel(page({ total: null, offset: 50 }))).toBe("51–51");
    expect(prevOffset(page({ offset: 0 }))).toBeNull();
    expect(prevOffset(page({ offset: 50 }))).toBe(0);
    expect(prevOffset(page({ offset: 20, limit: 50 }))).toBe(0);
    expect(prevOffset(page({ offset: 100 }))).toBe(50);
  });
});

describe("reason codes", () => {
  it("equal the Rust table (the shared fixture both sides read)", () => {
    const fx = fx2("reason-codes.json") as { reasons: Array<{ code: string; message: string }> };
    expect(Object.entries(REASON_TEXT)).toEqual(fx.reasons.map((r) => [r.code, r.message]));
    expect(fx.reasons.map((r) => r.code)).toEqual(expect.arrayContaining(["not_configured", "no_password", "bad_password", "rate_limited", "unreachable", "tls", "server_error", "route_missing", "malformed"]));
  });

  it("every message is fixed text: no placeholder, no server or password wording", () => {
    for (const m of Object.values(REASON_TEXT)) {
      expect(m).not.toMatch(/[{}%$]|undefined|\bbody\b/i);
      expect(m.length).toBeLessThan(90);
    }
  });
});

describe("errors and motion", () => {
  it("describes codes, and a stranger plainly", () => {
    expect(describeError({ code: "bad_password" })).toBe("The control center refused the saved password. Set it again.");
    expect(describeError({ code: "route_missing" })).toBe("Not available on this control center.");
    expect(describeError(new Error("secret detail"))).toBe("The read failed.");
    expect(describeError(null)).toBe("The read failed.");
  });

  it("motion is off under reduced-motion and when it cannot be asked", () => {
    const mm = (matches: boolean) => ({ matchMedia: (q: string) => ({ matches: q.includes("reduce") && matches }) });
    expect(motionAllowed(mm(false))).toBe(true);
    expect(motionAllowed(mm(true))).toBe(false);
    expect(motionAllowed({})).toBe(false);
    expect(motionAllowed(undefined)).toBe(false);
    expect(motionAllowed({ matchMedia: () => { throw new Error("x"); } })).toBe(false);
  });
});
