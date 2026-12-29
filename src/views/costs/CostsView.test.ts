import { afterEach, describe, expect, it } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import CostsView from "./CostsView.svelte";
import { buildCostRows, parseCostLines, type CostClient } from "../../agent/costs/cost-model";
import { readFileSync } from "node:fs";
import { join } from "node:path";

let app: ReturnType<typeof mount> | undefined;
const clients: CostClient[] = [
  { slug: "acme", client: "Acme Logistics", fleet: "acme-pod", fee: 4500, currency: "USD" },
  { slug: "globex", client: "Globex Retail", fleet: "globex-pod", fee: 3200.5, currency: "EUR" },
];
const parsed = parseCostLines(readFileSync(join(__dirname, "../../../fixtures/costs/costs.jsonl"), "utf8"));
const built = buildCostRows({ clients, records: parsed.records });
const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;
const row = (slug: string, month: string) => q(`cost-row-${slug}-${month}`)!;
const cell = (slug: string, month: string, id: string) => row(slug, month).querySelector(`[data-testid=${id}]`)!.textContent!.replace(/\s+/g, " ").trim();

async function render(props: { rows: typeof built.rows; errors?: typeof parsed.errors }) {
  app = mount(CostsView, { target: document.body, props });
  await tick();
  flushSync();
}
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

describe("CostsView", () => {
  it("shows the list-price equivalent in its own, plainly labelled column", async () => {
    await render({ rows: built.rows, errors: [...parsed.errors, ...built.errors] });
    expect(q("costs-list-heading")?.textContent).toBe("API list-price equivalent (usage, not spend)");
    expect(cell("acme", "2026-10", "cost-list")).toContain("$502.50");
    expect(q("costs-list-note")?.textContent).toContain("Usage, not spend");
    expect(q("costs-list-note")?.textContent).toContain("Unverified list prices");
  });

  it("takes spend, % of fee and margin from billed figures only", async () => {
    await render({ rows: built.rows });
    // a billed month
    const api = row("acme", "2026-11");
    expect(api.dataset.label).toBe("billed");
    expect(cell("acme", "2026-11", "cost-spend")).toBe("$410.25");
    expect(cell("acme", "2026-11", "cost-pct")).toBe("9.12%");
    expect(cell("acme", "2026-11", "cost-margin")).toBe("$4,089.75");
    expect(cell("acme", "2026-11", "cost-list")).toContain("$51.00"); // beside it, not in it
    // a subscription month has a list figure and no spend: "no billed source", not a number
    const sub = row("acme", "2026-10");
    expect(sub.dataset.label).toBe("no billed source");
    expect(cell("acme", "2026-10", "cost-spend")).toBe("no billed source");
    expect(cell("acme", "2026-10", "cost-pct")).toBe("no billed source");
    expect(cell("acme", "2026-10", "cost-margin")).toBe("no billed source");
    expect(cell("acme", "2026-10", "cost-label")).toBe("no billed source");
    expect(sub.textContent).not.toContain("502.50 ·"); // the list figure never appears as spend
  });

  it("marks a partial month with the days it covers", async () => {
    await render({ rows: built.rows });
    expect(cell("globex", "2026-11", "cost-partial")).toBe("partial: 11 of 30 days");
    expect(q("cost-partial") && row("acme", "2026-10").querySelector("[data-testid=cost-partial]")).toBeNull();
  });

  it("shows no data, not 0, and never labels anything an estimate or a cost", async () => {
    await render({ rows: built.rows });
    expect(cell("globex", "2026-10", "cost-spend")).toBe("no data");
    expect(cell("globex", "2026-10", "cost-list")).toBe("no data");
    expect(cell("globex", "2026-10", "cost-label")).toBe("no data");
    expect(document.body.textContent).not.toMatch(/\bestimate\b/i);
  });

  it("flags a currency mismatch on billed spend", async () => {
    const billedGlobex = { ...parsed.records[1], fleet: "globex-pod", month: "2026-11" };
    const rows = buildCostRows({ clients, records: [billedGlobex] }).rows;
    await render({ rows });
    expect(cell("globex", "2026-11", "cost-pct")).toBe("currency mismatch");
    expect(row("globex", "2026-11").textContent).toContain("€3,200.50");
    expect(row("globex", "2026-11").querySelector("[data-testid=cost-note]")?.textContent).toContain("fee is EUR");
  });

  it("lists the malformed record under Problems and has no write actions", async () => {
    await render({ rows: built.rows, errors: parsed.errors });
    expect(q("costs-problems")?.textContent).toContain("line 4");
    expect(document.querySelectorAll("button, input, textarea, select").length).toBe(0);
  });

  it("renders text, never markup, for hostile client names", async () => {
    const rows = buildCostRows({ clients: [{ ...clients[0], client: "<img src=x onerror=alert(1)>" }], records: parsed.records }).rows;
    await render({ rows });
    expect(document.querySelector("img")).toBeNull();
    expect(document.body.textContent).toContain("<img src=x onerror=alert(1)>");
  });

  it("says so when there is nothing to show", async () => {
    await render({ rows: [] });
    expect(q("costs-empty")?.textContent).toContain("No clients");
  });
});
