import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { installMockIpc } from "../../testing/mock-ipc";
import { brainMock, resetBrainMock, seedBrains } from "../../testing/mocks/brain";
import type { Services } from "../../app/services";
import type { BrainItem } from "../../ipc/brain-types";
import BrainPanel from "./BrainPanel.svelte";
import ResultList from "./ResultList.svelte";
import type { MergedRow } from "./merge";

beforeAll(() => installMockIpc());
let app: ReturnType<typeof mount> | undefined;
beforeEach(() => {
  resetBrainMock();
  seedBrains([
    { name: "Alpha", preset: "gbrain", health: "connected" },
    { name: "Beta", preset: "gbrain", health: "connected" },
  ]);
});
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

const settle = async () => {
  for (let i = 0; i < 10; i++) {
    await new Promise((r) => setTimeout(r, 5));
    await tick();
  }
  flushSync();
};

function kv(initial: Record<string, string> = {}) {
  const m = new Map(Object.entries(initial));
  return { m, get: async (k: string) => m.get(k) ?? null, set: async (k: string, v: string) => void m.set(k, v) };
}
const both = () => ({ "ui:brain:scope:v": JSON.stringify({ mode: "selected", ids: ["mock-1", "mock-2"] }) });

async function render(initial: Record<string, string> = {}) {
  app = mount(BrainPanel, { target: document.body, props: { services: {} as Services, vaultId: "v", state: kv(initial) } });
  await settle();
}
const q = (s: string) => document.querySelector<HTMLElement>(s);
const qa = (s: string) => [...document.querySelectorAll<HTMLElement>(s)];

async function submit(kind: "search" | "recall", text: string) {
  const input = q(`[data-testid="brain-${kind}-input"]`) as HTMLInputElement;
  input.value = text;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  await tick();
  q(`[data-testid="brain-${kind}-submit"]`)!.click();
  await settle();
}

describe("Search and Recall tabs", () => {
  it("fan_out_rows_each_show_a_brain_badge", async () => {
    await render(both());
    await submit("search", "cats");
    const results = qa('[data-testid="brain-search-tab"] [data-testid="brain-result"]');
    expect(results).toHaveLength(5);
    for (const r of results) expect(r.querySelector('[data-testid="brain-badge"]')!.textContent).toMatch(/^(Alpha|Beta)$/);
    const badges = new Set(results.map((r) => r.querySelector('[data-testid="brain-badge"]')!.textContent));
    expect(badges).toEqual(new Set(["Alpha", "Beta"]));
    expect(q('[data-testid="brain-searching-in"]')!.textContent).toBe("Searching in: Alpha, Beta");
  });

  it("collapsed_row_shows_both_origins", async () => {
    await render(both());
    await submit("search", "cats");
    const shared = qa('[data-testid="brain-result"]').filter((r) => r.textContent?.includes("Shared doc"));
    expect(shared).toHaveLength(1);
    expect(shared[0].querySelector('[data-testid="brain-also"]')!.textContent).toMatch(/^also in (Alpha|Beta)$/);
  });

  it("single_brain_scope_searches_only_the_active_brain", async () => {
    await render();
    await submit("search", "cats");
    const badges = qa('[data-testid="brain-badge"]').map((b) => b.textContent);
    expect(new Set(badges)).toEqual(new Set(["Alpha"]));
    expect(brainMock.calls.find((c) => c.name === "brain_search")!.args.brainIds).toEqual(["mock-1"]);
  });

  it("stale_marker_and_error_chip_leave_other_rows", async () => {
    brainMock.behavior["mock-1"] = "offline-stale";
    brainMock.behavior["mock-2"] = "error";
    await render(both());
    await submit("search", "cats");
    expect(qa('[data-testid="brain-stale"]').length).toBeGreaterThan(0);
    const chips = qa('[data-testid="brain-run-chip"]').map((c) => c.textContent);
    expect(chips).toEqual(["Alpha: offline, cached results", "Beta: error (offline)"]);
    expect(qa('[data-testid="brain-result"]')).toHaveLength(3);
  });

  it("hostile_query_text_is_rendered_as_text", async () => {
    await render();
    const hostile = "<img src=x onerror=window.__pwn=1>";
    await submit("search", hostile);
    expect(qa('[data-testid="brain-result-title"]')[0].textContent).toContain(hostile);
    expect(document.querySelector("img")).toBeNull();
  });

  it("switching_active_brain_after_submit_does_not_change_the_running_search", async () => {
    brainMock.behavior["mock-1"] = "slow";
    await render();
    await submit("search", "cats");
    expect(q('[data-testid="brain-searching-in"]')!.textContent).toBe("Searching in: Alpha");
    const sel = q('[data-testid="brain-switcher"]') as HTMLSelectElement;
    sel.value = "mock-2";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(q('[data-testid="brain-searching-in"]')!.textContent).toBe("Searching in: Alpha");
    expect(brainMock.calls.filter((c) => c.name === "brain_search")).toHaveLength(1);
    expect(q('[data-testid="brain-search-cancel"]')).not.toBeNull();
    q('[data-testid="brain-search-cancel"]')!.click();
    await settle();
    expect(q('[data-testid="brain-search-cancel"]')).toBeNull();
    expect(q('[data-testid="brain-run-chip"]')!.textContent).toBe("Alpha: cancelled");
  });

  it("recall_tab_uses_recall_rows", async () => {
    await render();
    q('[data-testid="brain-subtab-recall"]')!.click();
    await settle();
    await submit("recall", "cats");
    expect(brainMock.calls.some((c) => c.name === "brain_recall")).toBe(true);
    const titles = qa('[data-testid="brain-recall-tab"] [data-testid="brain-result-title"]').map((t) => t.textContent);
    expect(titles).toEqual(["Alpha fact 1", "Alpha fact 2"]);
  });

  it("tabs_exist_only_for_exposed_slots", async () => {
    resetBrainMock();
    seedBrains([{ name: "Plain", health: "connected" }]);
    await render();
    expect(q('[data-testid="brain-subtab-search"]')).not.toBeNull();
    expect(q('[data-testid="brain-subtab-recall"]')).toBeNull();
  });
});

describe("ResultList", () => {
  const row = (over: Partial<MergedRow> = {}, item: Partial<BrainItem> = {}): MergedRow => {
    const primary: BrainItem = { brainId: "a", brainName: "A", id: "1", title: "T", snippet: "S", uri: null, score: null, rank: 1, kind: "search", stale: false, degraded: false, ...item };
    return { key: "k", primary, origins: [{ brainId: "a", brainName: "A", rank: 1, id: "1" }], score: 1, stale: false, degraded: false, ...over };
  };

  it("degraded_marker_and_inert_hostile_uri", async () => {
    const hostile = "javascript:alert(1)<script>x</script>";
    app = mount(ResultList, { target: document.body, props: { rows: [row({ degraded: true }, { uri: hostile, title: "<b>t</b>" })] } });
    await settle();
    expect(q('[data-testid="brain-degraded"]')).not.toBeNull();
    expect(q('[data-testid="brain-result-title"]')!.textContent).toBe("<b>t</b>");
    q(".lattice-brain-result-btn")!.click();
    await settle();
    expect(q('[data-testid="brain-result-uri"]')!.textContent).toBe(hostile);
    expect(document.querySelector("a, b, script")).toBeNull();
  });
});
