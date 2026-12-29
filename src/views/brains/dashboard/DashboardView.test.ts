import { afterEach, describe, expect, it } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import DashboardView from "./DashboardView.svelte";
import type { DashboardSnapshot, DashboardSource, DashPoint, Days, ListKind, ListPage } from "./dashboard-types";

const fx = (n: string) => JSON.parse(readFileSync(join(__dirname, "../../../../fixtures/dashboard", n), "utf8"));
const snap: DashboardSnapshot = fx("snapshot.json");
const points: DashPoint[] = fx("history-brain_score.json");
const page0: ListPage = fx("list-pages-0.json");
const page2: ListPage = fx("list-pages-2.json");

let app: ReturnType<typeof mount> | undefined;
const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;
const text = (id: string) => q(id)?.textContent?.replace(/\s+/g, " ").trim() ?? null;
const settle = async () => {
  for (let i = 0; i < 6; i++) {
    await tick();
    await Promise.resolve();
  }
  flushSync();
};
const click = async (id: string) => {
  q(id)!.click();
  await settle();
};

interface Calls {
  get: number;
  refresh: number;
  history: Array<[string, Days]>;
  list: Array<[ListKind, number]>;
}

function source(over: Partial<DashboardSource> = {}): { src: DashboardSource; calls: Calls } {
  const calls: Calls = { get: 0, refresh: 0, history: [], list: [] };
  const src: DashboardSource = {
    async get() {
      calls.get++;
      return snap;
    },
    async refresh() {
      calls.refresh++;
      return snap;
    },
    async history(_b, metric, days) {
      calls.history.push([metric, days]);
      return points;
    },
    async list(_b, kind, offset) {
      calls.list.push([kind, offset]);
      return offset === 0 ? page0 : page2;
    },
    ...over,
  };
  return { src, calls };
}

async function render(src: DashboardSource, extra: Record<string, unknown> = {}) {
  app = mount(DashboardView, { target: document.body, props: { source: src, brainId: "b1", now: () => snap.now, ...extra } });
  await settle();
}
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

describe("DashboardView", () => {
  it("paints every section from the cache with its age and badge", async () => {
    const { src, calls } = source();
    await render(src);
    expect(calls.get).toBe(1);
    expect(calls.refresh).toBe(0);
    expect(q("dash-section-sec.pages")!.dataset.badge).toBe("fresh");
    expect(text("dash-section-sec.pages")).toContain("read 5m ago");
    expect(text("dash-section-sec.pages")).toContain("count 120");
    expect(q("dash-section-sec.health")!.dataset.badge).toBe("stale");
  });

  it("a failed read keeps the last good value with an error mark", async () => {
    await render(source().src);
    const s = q("dash-section-sec.orphans")!;
    expect(s.dataset.badge).toBe("kept");
    expect(s.textContent).toContain("last good read 2h ago");
    expect(s.textContent).toContain("The newest read failed: the control center failed (HTTP 503)");
    expect(s.textContent).toContain("count 4");
    expect(s.textContent).toContain("error, showing last good");
  });

  it("never read says 'not read yet', and an older release says 'not available on this control center'", async () => {
    await render(source().src);
    expect(text("dash-section-sec.sources")).toContain("not read yet");
    expect(q("dash-section-sec.lint")!.dataset.badge).toBe("error");
    expect(q("dash-section-sec.lint")!.textContent).not.toMatch(/count|\b0\b/);
    expect(text("dash-usage-usage_28")).toContain("not available on this control center");
    expect(text("dash-usage-usage_90")).toContain("the control center failed (HTTP 503)");
    expect(q("dash-usage-usage_7")!.querySelectorAll("tbody tr")).toHaveLength(2);
  });

  it("trends for 7, 28 and 90 days: the window buttons re-ask the cache", async () => {
    const { src, calls } = source();
    await render(src);
    expect(calls.history).toContainEqual(["health.brain_score", 28]);
    expect(q("dash-trend-health.brain_score")!.dataset.kind).toBe("line");
    expect(text("dash-trend-health.brain_score")).toContain("Now 88, up 16 over 28 days");
    await click("dash-window-7");
    expect(calls.history).toContainEqual(["health.brain_score", 7]);
    expect(text("dash-trend-health.brain_score")).toContain("over 7 days");
    await click("dash-window-90");
    expect(text("dash-trend-health.brain_score")).toContain("Now 88, up 28 over 90 days");
    expect(q("dash-window-90")!.getAttribute("aria-pressed")).toBe("true");
  });

  it("no points yet is said, not drawn as zero", async () => {
    const { src } = source({ history: async () => [] });
    await render(src);
    expect(q("dash-trend-health.brain_score")!.dataset.kind).toBe("none");
    expect(text("dash-trend-health.brain_score")).toContain("No points in this window yet.");
    expect(q("dash-trend-health.brain_score")!.querySelector("svg")).toBeNull();
  });

  it("a failed trend read keeps the points already shown and says so", async () => {
    let fail = false;
    const { src } = source({
      history: async () => {
        if (fail) throw { code: "timeout" };
        return points;
      },
    });
    await render(src);
    fail = true;
    await click("dash-window-7");
    expect(text("dash-points-error")).toBe("The control center did not answer in time. Showing the points read before.");
    expect(q("dash-trend-health.brain_score")!.dataset.kind).toBe("line");
  });

  it("Refresh reads the control center and a failure leaves the cache on screen with the reason", async () => {
    const { src, calls } = source();
    await render(src);
    await click("dash-refresh");
    expect(calls.refresh).toBe(1);
    expect(q("dash-load-error")).toBeNull();
    const failing = source({ refresh: async () => Promise.reject({ code: "bad_password" }) });
    document.body.replaceChildren();
    if (app) unmount(app);
    await render(failing.src);
    await click("dash-refresh");
    expect(text("dash-load-error")).toBe("The control center refused the saved password. Set it again. Showing what was read before.");
    expect(q("dash-section-sec.pages")).not.toBeNull();
  });

  it("when nothing can be read the page says so and shows no zeros", async () => {
    const { src } = source({ get: async () => Promise.reject({ code: "no_password" }) });
    await render(src);
    expect(text("dash-load-error")).toContain("No control-center password is saved for this brain.");
    expect(document.querySelectorAll("[data-testid^=dash-section-]")).toHaveLength(0);
    expect(q("dash-trend-none")).not.toBeNull();
  });

  it("pages a list and keeps the page when a later read fails", async () => {
    let fail = false;
    const { src, calls } = source({
      list: async (_b, kind, offset) => {
        if (fail) throw { code: "server_error" };
        calls_list.push([kind, offset]);
        return offset === 0 ? page0 : page2;
      },
    });
    const calls_list: Array<[ListKind, number]> = [];
    void calls;
    await render(src);
    expect(text("dash-list-label")).toBe("1–2 of 5");
    expect(q("dash-list-rows")!.querySelectorAll("li")).toHaveLength(2);
    expect((q("dash-prev") as HTMLButtonElement).disabled).toBe(true);
    await click("dash-next");
    expect(calls_list.at(-1)).toEqual(["pages", 2]);
    expect(text("dash-list-label")).toBe("3–4 of 5");
    expect((q("dash-prev") as HTMLButtonElement).disabled).toBe(false);
    await click("dash-prev");
    expect(calls_list.at(-1)).toEqual(["pages", 0]);
    fail = true;
    await click("dash-next");
    expect(text("dash-list-error")).toBe("The control center reported an error. Showing the page read before.");
    expect(text("dash-list-label")).toBe("1–2 of 5");
  });

  it("renders a brain's text as text, never as HTML", async () => {
    await render(source().src);
    const rows = q("dash-list-rows")!;
    expect(rows.textContent).toContain("Alpha <b>project</b>");
    expect(rows.querySelector("b")).toBeNull();
  });

  it("switching the list kind asks for the first page of that kind", async () => {
    const { src, calls } = source();
    await render(src);
    await click("dash-list-tags");
    expect(calls.list.at(-1)).toEqual(["tags", 0]);
    expect(q("dash-list-tags")!.getAttribute("aria-pressed")).toBe("true");
  });

  it("respects reduced motion: no draw animation class, and the stylesheet turns it off", async () => {
    await render(source().src, { reducedMotion: true });
    expect(q("dashboard")!.dataset.reducedMotion).toBe("1");
    expect(document.querySelectorAll("path.draw")).toHaveLength(0);
    expect(document.querySelectorAll("path.line").length).toBeGreaterThan(0);
    unmount(app!);
    document.body.replaceChildren();
    await render(source().src, { reducedMotion: false });
    expect(document.querySelectorAll("path.draw").length).toBeGreaterThan(0);
    const css = readFileSync(join(__dirname, "DashboardView.svelte"), "utf8");
    expect(css).toMatch(/@media \(prefers-reduced-motion: reduce\)\s*\{[^}]*\.line\.draw\s*\{[^}]*animation: none/);
  });

  it("names no undefined theme variable and no literal colour", () => {
    const css = readFileSync(join(__dirname, "DashboardView.svelte"), "utf8");
    const shell = readFileSync(join(__dirname, "../../../app/shell.css"), "utf8");
    const defined = new Set([...shell.matchAll(/(--[a-z-]+)\s*:/g)].map((m) => m[1]));
    const vars = [...new Set([...css.matchAll(/var\((--[a-z-]+)/g)].map((m) => m[1]))].filter((v) => v !== "--cols");
    for (const v of vars) expect(defined.has(v), `undefined css var ${v}`).toBe(true);
    expect(css).not.toMatch(/#[0-9a-fA-F]{3,8}\b/);
  });

  it("stores nothing and calls no webview command itself (the page reads through a DashboardSource)", () => {
    const files = ["DashboardView.svelte", "dashboard-model.ts", "dashboard-types.ts"].map((f) => readFileSync(join(__dirname, f), "utf8")).join("\n");
    expect(files).not.toMatch(/invoke\(|@tauri-apps|localStorage|sessionStorage|cookie|Authorization|keychain/i);
  });
});
