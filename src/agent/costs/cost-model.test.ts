// @vitest-environment node
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { buildCostRows, parseCostLines, parseCostRecord, type CostClient, type CostRecord } from "./cost-model";
import { PRICE_TABLE_VERSION, priceTokens } from "./price-table";

const fixture = () => readFileSync(join(__dirname, "../../../fixtures/costs/costs.jsonl"), "utf8");
// The registry is a plain input built here, not LCC-01's fixture.
const clients: CostClient[] = [
  { slug: "acme", client: "Acme Logistics", fleet: "acme-pod", fee: 4500, currency: "USD" },
  { slug: "globex", client: "Globex Retail", fleet: "globex-pod", fee: 3200.5, currency: "EUR" },
];
const usdClients: CostClient[] = clients.map((c) => ({ ...c, currency: "USD" }));
const rowOf = (rows: ReturnType<typeof buildCostRows>["rows"], slug: string, month: string) => rows.find((r) => r.slug === slug && r.month === month)!;

describe("parseCostLines", () => {
  it("loads three good records and reports the malformed one, never throwing", () => {
    const { records, errors } = parseCostLines(fixture());
    expect(records.map((r) => `${r.fleet} ${r.month} ${r.cost.map((c) => c.basis).join("+")}`)).toEqual([
      "acme-pod 2026-10 api-list-equivalent+billed",
      "acme-pod 2026-11 api-list-equivalent+billed",
      "globex-pod 2026-11 api-list-equivalent+billed",
    ]);
    expect(errors).toHaveLength(1);
    expect(errors[0]).toMatchObject({ where: "line 4", message: expect.stringContaining("fleet") });
  });

  it("reports bad JSON; blank lines are ignored", () => {
    const ok = JSON.stringify({ fleet: "a", month: "2026-01", days_covered: 31, days_in_month: 31, partial: false, tokens: [], cost: [] });
    const r = parseCostLines(`not json\n\n${ok}\n`);
    expect(r.records).toHaveLength(1);
    expect(r.errors).toEqual([{ where: "line 1", message: "not valid JSON" }]);
  });

  it("rejects the old single-object cost shape with a clear reason", () => {
    const old = { fleet: "a", month: "2026-01", days_covered: 31, days_in_month: 31, partial: false, tokens: [], cost: { usd: 1, basis: "billed" } };
    expect(parseCostRecord(old)).toEqual({ error: "cost must be a list with one entry per basis" });
  });
});

describe("parseCostRecord", () => {
  const ok = { fleet: "a-pod", month: "2026-01", days_covered: 31, days_in_month: 31, partial: false, tokens: [], cost: [{ basis: "billed", usd: 1 }] };
  const bad = (over: Record<string, unknown>) => {
    const r = parseCostRecord({ ...ok, ...over });
    return "error" in r ? r.error : "ok";
  };
  it("rejects each malformed field", () => {
    expect(bad({ fleet: "A B" })).toContain("fleet");
    expect(bad({ month: "2026-13" })).toContain("month");
    expect(bad({ month: "26-1" })).toContain("month");
    expect(bad({ tokens: "x" })).toContain("tokens");
    expect(bad({ tokens: [{ model: "m", messages: -1, input: 0, output: 0, cache_read: 0, cache_write: 0 }] })).toContain("numbers of 0 or more");
    expect(bad({ cost: [{ basis: "billed", usd: -1 }] })).toContain("usd");
    expect(bad({ cost: [{ basis: "estimate", usd: 1 }] })).toContain("basis");
    expect(bad({ cost: [{ basis: "billed", usd: 1 }, { basis: "billed", usd: 2 }] })).toContain("two billed entries");
    expect(bad({ cost: [null] })).toContain("object");
    expect(parseCostRecord(null)).toEqual({ error: "not an object" });
  });
  it("checks the days and the partial flag", () => {
    expect(bad({ days_in_month: 0 })).toContain("days_in_month");
    expect(bad({ days_in_month: 32 })).toContain("days_in_month");
    expect(bad({ days_covered: 0 })).toContain("days_covered");
    expect(bad({ days_covered: 32 })).toContain("days_covered");
    expect(bad({ days_covered: 10.5, partial: true })).toContain("days_covered");
    expect(bad({ days_covered: 11, partial: false })).toContain("partial");
    expect(bad({ partial: true })).toContain("partial");
    expect(bad({ days_covered: 11, days_in_month: 30, partial: true })).toBe("ok");
    expect(bad({ cost: [] })).toBe("ok"); // no basis at all is a legal record: "no billed source"
  });
  it("caps long strings", () => {
    const r = parseCostRecord({ ...ok, cost: [{ basis: "billed", usd: 1, source: "s".repeat(500) }] });
    expect("record" in r && r.record.cost[0].source.length).toBe(200);
  });
});

describe("priceTokens", () => {
  it("prices each token class separately and returns null for an unknown model", () => {
    const t = { model: "claude-opus-5-5", messages: 1, input: 1_000_000, output: 2_000_000, cache_read: 100_000_000, cache_write: 10_000_000 };
    expect(priceTokens([t])).toBe(502.5); // 15 + 150 + 150 + 187.5
    expect(priceTokens([t, { ...t, model: "claude-unknown-9" }])).toBeNull();
    expect(priceTokens([])).toBe(0);
    expect(priceTokens([{ ...t, model: "__proto__" }])).toBeNull();
  });
});

describe("buildCostRows", () => {
  const { records } = parseCostLines(fixture());

  it("keeps the list-price equivalent apart from billed spend", () => {
    const { rows } = buildCostRows({ clients: usdClients, records });
    expect(rows.map((r) => `${r.slug} ${r.month}`)).toEqual(["acme 2026-10", "acme 2026-11", "globex 2026-10", "globex 2026-11"]);
    // a subscription month: a list-price figure priced from tokens, and NO spend, % of fee or margin
    expect(rowOf(rows, "acme", "2026-10")).toMatchObject({
      listEquivalent: 502.5,
      priceTable: PRICE_TABLE_VERSION,
      spend: "no billed source",
      percentOfFee: "no billed source",
      margin: "no billed source",
      label: "no billed source",
      partial: false,
    });
    // an API month: billed spend drives spend, % of fee and margin; the list figure sits beside it, not in them
    expect(rowOf(rows, "acme", "2026-11")).toMatchObject({
      listEquivalent: 51,
      spend: 410.25,
      percentOfFee: 9.12,
      margin: 4089.75,
      label: "billed",
      billedSource: "provider-cost-report",
    });
  });

  it("never derives spend, % of fee or margin from the list-price figure", () => {
    const { rows } = buildCostRows({ clients: usdClients, records });
    for (const r of rows.filter((x) => x.label !== "billed")) {
      expect(typeof r.spend).toBe("string");
      expect(typeof r.percentOfFee).toBe("string");
      expect(typeof r.margin).toBe("string");
    }
    expect(rowOf(rows, "globex", "2026-11").listEquivalent).toBe(51); // a number exists, and still no spend
    expect(rowOf(rows, "globex", "2026-11").spend).toBe("no billed source");
  });

  it("marks a partial month and says how many days it covers", () => {
    const { rows } = buildCostRows({ clients: usdClients, records });
    const g = rowOf(rows, "globex", "2026-11");
    expect(g).toMatchObject({ partial: true, daysCovered: 11, daysInMonth: 30 });
    expect(g.notes).toContain("partial month: 11 of 30 days");
    expect(rowOf(rows, "acme", "2026-11").partial).toBe(false);
  });

  it("says no data, never 0, for a month with no record", () => {
    const { rows } = buildCostRows({ clients: usdClients, records });
    expect(rowOf(rows, "globex", "2026-10")).toMatchObject({
      listEquivalent: "no data",
      spend: "no data",
      percentOfFee: "no data",
      margin: "no data",
      label: "no data",
      partial: false,
      daysCovered: null,
    });
    expect(rows.some((r) => r.spend === 0 || r.listEquivalent === 0)).toBe(false);
  });

  it("never mixes currencies: a billed figure against a non-USD fee is flagged, not compared", () => {
    const billedGlobex: CostRecord = { ...records[1], fleet: "globex-pod", month: "2026-11" };
    const { rows } = buildCostRows({ clients, records: [billedGlobex] });
    const g = rowOf(rows, "globex", "2026-11");
    expect(g).toMatchObject({ spend: 410.25, percentOfFee: "currency mismatch", margin: "currency mismatch", feeCurrency: "EUR" });
    expect(g.notes).toContain("spend is USD, fee is EUR: not compared");
  });

  it("handles a zero fee, an unpriced model and a price table mismatch", () => {
    const sub = records[0];
    const zero = buildCostRows({ clients: [{ ...usdClients[0], fee: 0 }], records: [records[1]] }).rows[0];
    expect(zero).toMatchObject({ spend: 410.25, percentOfFee: "n/a", margin: -410.25 });
    const unpriced = buildCostRows({
      clients: usdClients,
      records: [{ ...sub, tokens: [{ model: "claude-unknown-9", messages: 1, input: 1, output: 1, cache_read: 1, cache_write: 1 }] }],
    }).rows[0];
    expect(unpriced.listEquivalent).toBe("no data");
    expect(unpriced.notes[0]).toContain("no price");
    const old = buildCostRows({
      clients: usdClients,
      records: [{ ...sub, cost: sub.cost.map((c) => (c.basis === "api-list-equivalent" ? { ...c, price_table: "old-2026-01" } : c)) }],
    }).rows[0];
    expect(old.notes[0]).toContain("record names price table old-2026-01");
    expect(old.priceTable).toBe(PRICE_TABLE_VERSION);
  });

  it("a record with no cost entries has no billed source and no list figure unless tokens can be priced", () => {
    const bare: CostRecord = { ...records[0], cost: [], tokens: [] };
    const r = buildCostRows({ clients: usdClients, records: [bare], months: ["2026-10"] }).rows[0];
    expect(r).toMatchObject({ listEquivalent: "no data", spend: "no billed source" });
  });

  it("uses a stated list-price usd as is, and reports a duplicate fleet-month, keeping the newest", () => {
    const stated: CostRecord = { ...records[1], generated_at: "2026-12-01T00:00:00Z", cost: [{ basis: "api-list-equivalent", usd: 100, source: "s", confidence: "c", price_table: null }] };
    const dup: CostRecord = { ...records[1], generated_at: "2026-12-02T00:00:00Z", cost: [{ basis: "api-list-equivalent", usd: 200, source: "s", confidence: "c", price_table: null }] };
    const { rows, errors } = buildCostRows({ clients: usdClients, records: [stated, dup], months: ["2026-11"] });
    expect(rowOf(rows, "acme", "2026-11").listEquivalent).toBe(200);
    expect(rowOf(rows, "acme", "2026-11").spend).toBe("no billed source"); // the list figure never becomes spend
    expect(errors).toEqual([{ where: "acme-pod 2026-11", message: expect.stringContaining("duplicate") }]);
  });

  it("limits to the months asked for and ignores invalid month inputs", () => {
    const { rows } = buildCostRows({ clients: usdClients, records, months: ["2026-11", "nope"] });
    expect(new Set(rows.map((r) => r.month))).toEqual(new Set(["2026-11"]));
  });

  it("handles no records and no clients", () => {
    expect(buildCostRows({ clients: usdClients, records: [] }).rows).toEqual([]);
    expect(buildCostRows({ clients: [], records }).rows).toEqual([]);
  });
});
