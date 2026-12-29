import { describe, expect, it, vi } from "vitest";
import { createServices } from "./services";
import { FakeBackend } from "../model/testing-backend";
import { MarkdownViewModel } from "./Workspace";
import {
  attachLayoutPersistence,
  layoutKey,
  MAX_LAYOUT_LEAVES,
  parseLayout,
  restoreLayout,
  serializeLayout,
  serializeToJson,
} from "./layout-persistence";

async function setup(extra: Record<string, string> = {}) {
  const backend = new FakeBackend({ "a.md": "alpha\n", "b.md": "beta\n", "c.md": "gamma\n", ...extra });
  const services = createServices(backend);
  await services.vault.load();
  const f = (p: string) => services.vault.getFileByPath(p)!;
  return { backend, services, ws: services.workspace, f };
}

async function buildSplitLayout(s: Awaited<ReturnType<typeof setup>>) {
  const l1 = await s.ws.openFile(s.f("a.md"));
  await s.ws.openFile(s.f("b.md"), { newLeaf: true });
  s.ws.setActiveLeaf(l1);
  const l3 = s.ws.splitLeaf(l1, "vertical")!;
  await s.ws.openFile(s.f("c.md"));
  (l3.view as MarkdownViewModel).mode = "reading";
  (l1.view as MarkdownViewModel).lastSelection = { anchor: 2, head: 4 };
  (l1.view as MarkdownViewModel).lastScroll = 0.25;
  return { l1, l3 };
}

describe("layout persistence", () => {
  it("roundtrips tabs, split, sizes, modes, cursor and scroll", async () => {
    const s = await setup();
    await buildSplitLayout(s);
    s.ws.rootSplit.sizes = [0.3, 0.7];
    const json = serializeToJson(s.ws);

    const t = await setup();
    expect(await restoreLayout(t.ws, json)).toBe(true);
    const out = serializeLayout(t.ws);
    const orig = serializeLayout(s.ws);
    const strip = (n: unknown): unknown => JSON.parse(JSON.stringify(n, (k, v) => (k === "id" || k === "activeLeafId" ? undefined : v)));
    expect(strip(out.root)).toEqual(strip(orig.root));
    expect(t.ws.rootSplit.sizes).toEqual([0.3, 0.7]);
    const reading = t.ws.getLeaves().find((l) => l.file === t.f("c.md"))!;
    expect(reading.getViewState().mode).toBe("reading");
    expect(t.ws.activeLeaf?.file).toBe(t.f("c.md"));
    // Cursor and scroll come back as pending values for the editor to apply.
    const a = t.ws.getLeaves().find((l) => l.file === t.f("a.md"))!.view as MarkdownViewModel;
    expect(a.pendingSelection).toEqual({ anchor: 2, head: 4 });
    expect(a.pendingScroll).toBe(0.25);
  });

  it("restores lazily: only each pane's visible tab loads its buffer", async () => {
    const s = await setup();
    await buildSplitLayout(s);
    const json = serializeToJson(s.ws);
    const t = await setup();
    await restoreLayout(t.ws, json);
    expect(t.services.bufferStore.has("b.md")).toBe(false);
    expect(t.services.bufferStore.has("a.md")).toBe(true);
  });

  it("drops leaves whose files no longer exist", async () => {
    const s = await setup();
    await buildSplitLayout(s);
    const json = serializeToJson(s.ws);
    const t = await setup();
    await t.services.vault.delete(t.f("b.md"));
    await restoreLayout(t.ws, json);
    expect(t.ws.getLeaves().map((l) => l.file?.path).sort()).toEqual(["a.md", "c.md"]);
  });

  it("collapses a pane whose files are all gone", async () => {
    const s = await setup();
    const l1 = await s.ws.openFile(s.f("a.md"));
    s.ws.splitLeaf(l1, "vertical");
    await s.ws.openFile(s.f("b.md"));
    const json = serializeToJson(s.ws);
    const t = await setup();
    await t.services.vault.delete(t.f("b.md"));
    await restoreLayout(t.ws, json);
    expect(t.ws.getTabGroups().length).toBe(1);
    expect(t.ws.rootSplit.children.length).toBe(1);
  });

  it("tolerates corrupt JSON and never throws", async () => {
    const t = await setup();
    for (const bad of ["{not json", "", "null", "[]", '{"version":1}', '{"version":1,"root":{"type":"nope"}}', '{"version":1,"root":{"type":"tabs","leaves":"x"}}']) {
      await expect(restoreLayout(t.ws, bad)).resolves.toBe(false);
    }
    await expect(restoreLayout(t.ws, null)).resolves.toBe(false);
    expect(t.ws.getLeaves()).toEqual([]);
    expect(t.ws.layoutReady).toBe(true);
  });

  it("ignores unknown versions", async () => {
    const s = await setup();
    await buildSplitLayout(s);
    const data = JSON.parse(serializeToJson(s.ws));
    data.version = 2;
    const t = await setup();
    expect(await restoreLayout(t.ws, JSON.stringify(data))).toBe(false);
    expect(t.ws.getLeaves()).toEqual([]);
  });

  it("caps the number of leaves and rejects absurd nesting", async () => {
    const t = await setup();
    const many = { type: "tabs", activeIndex: 0, leaves: Array.from({ length: 500 }, (_, i) => ({ id: `l${i}`, path: "a.md", mode: "live" })) };
    const parsed = parseLayout(t.ws, JSON.stringify({ version: 1, root: many, activeLeafId: null }));
    expect(parsed && parsed.spec.kind === "tabs" ? parsed.spec.leaves.length : -1).toBe(MAX_LAYOUT_LEAVES);
    let deep: unknown = { type: "tabs", activeIndex: 0, leaves: [{ id: "x", path: "a.md", mode: "live" }] };
    for (let i = 0; i < 8; i++) deep = { type: "split", direction: i % 2 ? "vertical" : "horizontal", sizes: [0.5, 0.5], children: [deep, deep] };
    expect(parseLayout(t.ws, JSON.stringify({ version: 1, root: deep, activeLeafId: null }))).toBeNull();
  });

  it("sanitizes hostile values (non-integer cursor, bad sizes, unknown mode)", async () => {
    const t = await setup();
    const root = {
      type: "split",
      direction: "vertical",
      sizes: [-1, "x"],
      children: [
        { type: "tabs", activeIndex: 9, leaves: [{ path: "a.md", mode: "weird", cursor: { anchor: -3, head: 1.5 }, scroll: 7 }] },
        { type: "tabs", activeIndex: 0, leaves: [{ path: "b.md", mode: "reading", scroll: 7 }] },
      ],
    };
    const p = parseLayout(t.ws, JSON.stringify({ version: 1, root, activeLeafId: 5 }))!;
    expect(p.activeLeafId).toBeNull();
    if (p.spec.kind !== "split") throw new Error("expected split");
    expect(p.spec.sizes).toEqual([0.5, 0.5]);
    const first = p.spec.children[0]!;
    if (first.kind !== "tabs") throw new Error("expected tabs");
    expect(first.leaves[0]).toMatchObject({ mode: "live" });
    expect(first.leaves[0]!.selection).toBeUndefined();
    expect(first.leaves[0]!.scroll).toBe(1);
  });

  it("restoring never writes and never dirties a buffer", async () => {
    const s = await setup();
    await buildSplitLayout(s);
    const json = serializeToJson(s.ws);
    const t = await setup();
    await restoreLayout(t.ws, json);
    expect(t.backend.count("write:")).toBe(0);
    expect(t.backend.count("create:")).toBe(0);
    for (const l of t.ws.getLeaves()) if (l.view instanceof MarkdownViewModel) expect(l.view.entry.save.state).toBe("clean");
  });

  it("builds a KV-safe key per vault", () => {
    expect(layoutKey("ABC-123")).toBe("layout:abc-123");
    expect(layoutKey("we ird/id")).toMatch(/^[a-z0-9][a-z0-9:_.-]{0,95}$/);
    expect(layoutKey("")).toBe("layout:default");
  });

  it("saves debounced on layout changes and flushes on demand", async () => {
    vi.useFakeTimers();
    try {
      const t = await setup();
      const set = vi.fn().mockResolvedValue(undefined);
      const p = attachLayoutPersistence(t.ws, "v1", { set }, 500);
      await t.ws.openFile(t.f("a.md"));
      await t.ws.openFile(t.f("b.md"), { newLeaf: true });
      expect(set).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(499);
      expect(set).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(2);
      expect(set).toHaveBeenCalledTimes(1);
      expect(set.mock.calls[0]![0]).toBe("layout:v1");
      expect(JSON.parse(set.mock.calls[0]![1] as string).version).toBe(1);
      t.ws.trigger("editor-state-change");
      await p.flush();
      expect(set).toHaveBeenCalledTimes(1); // unchanged layout is not rewritten
      p.dispose();
      t.ws.trigger("layout-change");
      await vi.advanceTimersByTimeAsync(1000);
      expect(set).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });
});
