import { describe, expect, it, vi } from "vitest";
import { FakeBackend } from "../model/testing-backend";
import { Vault } from "../model/Vault";
import { BufferStore } from "./BufferStore";
import { MarkdownViewModel, UnsupportedViewModel, Workspace, WorkspaceSplit, WorkspaceTabs } from "./Workspace";

async function setup() {
  const backend = new FakeBackend({
    "a.md": "alpha\n",
    "b.md": "beta\n",
    "sub/c.md": "gamma\n",
    "sub/dup.md": "d1\n",
    "dup.md": "d2\n",
    "img.png": "x",
  });
  const vault = new Vault(backend);
  await vault.load();
  const buffers = new BufferStore(vault, () => []);
  const ws = new Workspace(vault, buffers);
  const events: string[] = [];
  for (const n of ["file-open", "active-leaf-change", "layout-change", "link-unresolved"]) {
    ws.on(n, () => events.push(n));
  }
  const f = (p: string) => vault.getFileByPath(p)!;
  return { backend, vault, buffers, ws, events, f };
}

describe("Workspace structure", () => {
  it("starts with a root split holding one empty tabs group", async () => {
    const { ws } = await setup();
    expect(ws.rootSplit.children.length).toBe(1);
    expect(ws.rootSplit.children[0]).toBeInstanceOf(WorkspaceTabs);
    expect(ws.getLeaves()).toEqual([]);
    expect(ws.getActiveFile()).toBeNull();
  });

  it("getLeaf(false) creates then reuses the active leaf; getLeaf(true) adds a new leaf", async () => {
    const { ws } = await setup();
    const l1 = ws.getLeaf(false);
    expect(ws.getLeaves().length).toBe(1);
    ws.setActiveLeaf(l1);
    expect(ws.getLeaf(false)).toBe(l1);
    const l2 = ws.getLeaf(true);
    expect(l2).not.toBe(l1);
    const l3 = ws.getLeaf("tab");
    expect(l3).not.toBe(l2);
    expect(ws.getLeaves().length).toBe(3);
  });

  it("onLayoutReady runs immediately once ready and queued before", async () => {
    const { ws } = await setup();
    const cb = vi.fn();
    ws.onLayoutReady(cb);
    expect(cb).not.toHaveBeenCalled();
    ws.setLayoutReady();
    expect(cb).toHaveBeenCalledTimes(1);
    ws.onLayoutReady(cb);
    expect(cb).toHaveBeenCalledTimes(2);
  });
});

describe("openFile", () => {
  it("opens a markdown file in a markdown view, fires events, sets the active file", async () => {
    const { ws, f, events } = await setup();
    const leaf = await ws.openFile(f("a.md"));
    expect(leaf.view).toBeInstanceOf(MarkdownViewModel);
    expect(ws.getActiveFile()).toBe(f("a.md"));
    expect(ws.getActiveViewOfType(MarkdownViewModel)?.file).toBe(f("a.md"));
    expect(ws.getLeavesOfType("markdown").length).toBe(1);
    expect(events).toContain("file-open");
    expect(events).toContain("active-leaf-change");
    expect(events).toContain("layout-change");
  });

  it("opens non-markdown files as unsupported", async () => {
    const { ws, f } = await setup();
    const leaf = await ws.openFile(f("img.png"));
    expect(leaf.view).toBeInstanceOf(UnsupportedViewModel);
    expect(ws.getLeavesOfType("unsupported").length).toBe(1);
  });

  it("activates an existing leaf instead of opening twice, with no backend writes", async () => {
    const { ws, f, backend } = await setup();
    const l1 = await ws.openFile(f("a.md"));
    await ws.openFile(f("b.md"), { newLeaf: true });
    const again = await ws.openFile(f("a.md"));
    expect(again).toBe(l1);
    expect(ws.activeLeaf).toBe(l1);
    expect(ws.getLeaves().length).toBe(2);
    expect(backend.count("write:")).toBe(0);
  });

  it("without newLeaf replaces the active leaf's file", async () => {
    const { ws, f } = await setup();
    const l1 = await ws.openFile(f("a.md"));
    const l2 = await ws.openFile(f("b.md"));
    expect(l2).toBe(l1);
    expect(ws.getLeaves().length).toBe(1);
    expect(l1.file).toBe(f("b.md"));
  });

  it("newLeaf opens a second tab and records the cursor target", async () => {
    const { ws, f } = await setup();
    await ws.openFile(f("a.md"));
    const l2 = await ws.openFile(f("b.md"), { newLeaf: true, line: 3, col: 2 });
    expect(ws.getLeaves().length).toBe(2);
    expect((l2.view as MarkdownViewModel).pendingCursor).toEqual({ line: 3, col: 2 });
  });
});

describe("BufferStore sharing and closing", () => {
  it("keeps one shared buffer per path across leaves", async () => {
    const { ws, f, buffers } = await setup();
    const l1 = await ws.openFile(f("a.md"));
    const l2 = await ws.openFile(f("a.md"), { newLeaf: true });
    expect(l1).not.toBe(l2);
    expect((l1.view as MarkdownViewModel).entry).toBe((l2.view as MarkdownViewModel).entry);
    expect(buffers.paths()).toEqual(["a.md"]);
  });

  it("closing a leaf activates the previous neighbor, else the next", async () => {
    const { ws, f } = await setup();
    const l1 = await ws.openFile(f("a.md"));
    const l2 = await ws.openFile(f("b.md"), { newLeaf: true });
    const l3 = await ws.openFile(f("sub/c.md"), { newLeaf: true });
    expect(ws.activeLeaf).toBe(l3);
    await ws.closeLeaf(l3);
    expect(ws.activeLeaf).toBe(l2);
    await ws.closeLeaf(l1);
    expect(ws.activeLeaf).toBe(l2);
    await ws.closeLeaf(l2);
    expect(ws.activeLeaf).toBeNull();
    expect(ws.getLeaves()).toEqual([]);
    expect(ws.activeTabs.children).toEqual([]);
  });

  it("closing flushes unsaved edits before the buffer is released", async () => {
    const { ws, f, backend, buffers } = await setup();
    const leaf = await ws.openFile(f("a.md"));
    const entry = (leaf.view as MarkdownViewModel).entry;
    entry.state = entry.state.update({ changes: { from: 0, insert: "edited " } }).state;
    entry.save.notifyDocChanged();
    expect(backend.count("write:")).toBe(0);
    await ws.closeLeaf(leaf);
    expect(backend.files.get("a.md")?.text).toBe("edited alpha\n");
    expect(buffers.has("a.md")).toBe(false);
  });

  it("closing one of two leaves on the same file keeps the buffer", async () => {
    const { ws, f, buffers } = await setup();
    const l1 = await ws.openFile(f("a.md"));
    await ws.openFile(f("a.md"), { newLeaf: true });
    await ws.closeLeaf(l1);
    expect(buffers.has("a.md")).toBe(true);
  });

  it("an external modify of a clean open buffer reloads it without writing", async () => {
    const { ws, f, backend, vault } = await setup();
    const leaf = await ws.openFile(f("a.md"));
    const entry = (leaf.view as MarkdownViewModel).entry;
    backend.externalWrite("a.md", "changed\n");
    await vault.applyChanges({ changes: [{ path: "a.md", kind: "modified" }], overflow: false });
    await vi.waitFor(() => expect(entry.state.sliceDoc()).toBe("changed\n"));
    expect(backend.count("write:")).toBe(0);
  });
});

describe("recent files and rename/delete", () => {
  it("tracks most recent distinct paths (max 20)", async () => {
    const { ws, f } = await setup();
    await ws.openFile(f("a.md"));
    await ws.openFile(f("b.md"));
    await ws.openFile(f("a.md"));
    expect(ws.getRecentFiles(5)).toEqual(["a.md", "b.md"]);
    for (let i = 0; i < 25; i++) ws["touchRecent"](`n${i}.md`);
    expect(ws.getRecentFiles(100).length).toBe(20);
  });

  it("updates recents and the buffer key on rename and drops them on delete", async () => {
    const { ws, f, vault, buffers } = await setup();
    await ws.openFile(f("a.md"));
    await ws.openFile(f("b.md"), { newLeaf: true });
    await vault.rename(f("a.md"), "a2.md");
    expect(ws.getRecentFiles()).toContain("a2.md");
    expect(ws.getRecentFiles()).not.toContain("a.md");
    expect(buffers.has("a2.md")).toBe(true);
    await vault.trash(f("b.md"));
    expect(ws.getRecentFiles()).not.toContain("b.md");
  });
});

describe("openLinkText", () => {
  it("resolves a unique basename and opens it", async () => {
    const { ws, f } = await setup();
    await ws.openLinkText("c", "a.md");
    expect(ws.getActiveFile()).toBe(f("sub/c.md"));
    await ws.openLinkText("b#Heading|alias", "a.md");
    expect(ws.getActiveFile()).toBe(f("b.md"));
  });

  it("prefers a full path match over an ambiguous basename", async () => {
    const { ws, f } = await setup();
    await ws.openLinkText("sub/dup", "a.md");
    expect(ws.getActiveFile()).toBe(f("sub/dup.md"));
    await ws.openLinkText("dup", "a.md");
    expect(ws.getActiveFile()).toBe(f("dup.md"));
  });

  it("ambiguous or missing links fire link-unresolved and open nothing", async () => {
    const { ws, f, events } = await setup();
    await ws.openFile(f("a.md"));
    await ws.openLinkText("nope", "a.md");
    expect(events).toContain("link-unresolved");
    expect(ws.getActiveFile()).toBe(f("a.md"));
  });

  it("uses a replaceable linkResolver", async () => {
    const { ws, f } = await setup();
    ws.linkResolver = () => f("b.md");
    await ws.openLinkText("whatever", "a.md");
    expect(ws.getActiveFile()).toBe(f("b.md"));
  });
});

describe("layout", () => {
  it("round-trips as plain JSON (version 1)", async () => {
    const { ws, f } = await setup();
    await ws.openFile(f("a.md"));
    const l2 = await ws.openFile(f("b.md"), { newLeaf: true, mode: "source" });
    expect(l2.getViewState().mode).toBe("source");
    const layout = JSON.parse(JSON.stringify(ws.getLayout()));
    expect(layout).toEqual({
      version: 1,
      leaves: [
        { path: "a.md", mode: "live" },
        { path: "b.md", mode: "source" },
      ],
      activeIndex: 1,
    });

    const other = await setup();
    await other.ws.loadLayout(layout);
    expect(other.ws.getLayout()).toEqual(layout);
    expect(other.ws.layoutReady).toBe(true);
  });

  it("skips missing files when loading", async () => {
    const { ws } = await setup();
    await ws.loadLayout({ version: 1, leaves: [{ path: "gone.md", mode: "live" }, { path: "a.md", mode: "live" }], activeIndex: 1 });
    expect(ws.getLayout().leaves.map((l) => l.path)).toEqual(["a.md"]);
  });
});

describe("Workspace splits", () => {
  it("splitLeaf opens the same file in a sibling pane and activates it", async () => {
    const { ws, f, events } = await setup();
    const l1 = await ws.openFile(f("a.md"));
    events.length = 0;
    const l2 = ws.splitLeaf(l1, "vertical")!;
    expect(l2).not.toBe(l1);
    expect(l2.file).toBe(f("a.md"));
    expect((l2.view as MarkdownViewModel).entry).toBe((l1.view as MarkdownViewModel).entry);
    expect(ws.activeLeaf).toBe(l2);
    expect(ws.getTabGroups().length).toBe(2);
    expect(ws.rootSplit.children.length).toBe(2);
    expect(ws.rootSplit.sizes).toEqual([0.5, 0.5]);
    expect(events).toContain("layout-change");
    expect(events).toContain("active-leaf-change");
  });

  it("a perpendicular split nests; the same axis stays flat", async () => {
    const { ws, f } = await setup();
    const l1 = await ws.openFile(f("a.md"));
    const l2 = ws.splitLeaf(l1, "vertical")!;
    const l3 = ws.splitLeaf(l2, "vertical")!;
    expect(ws.rootSplit.children.length).toBe(3);
    const l4 = ws.splitLeaf(l3, "horizontal")!;
    const nested = ws.rootSplit.children[2] as { direction: string; children: unknown[] };
    expect(nested.direction).toBe("horizontal");
    expect(nested.children.length).toBe(2);
    expect(ws.activeLeaf).toBe(l4);
  });

  it("different notes in different panes", async () => {
    const { ws, f } = await setup();
    const l1 = await ws.openFile(f("a.md"));
    const l2 = ws.splitLeaf(l1, "vertical")!;
    await ws.openFile(f("b.md"), { newLeaf: false });
    expect(l2.file).toBe(f("b.md"));
    expect(l1.file).toBe(f("a.md"));
  });

  it("nesting is limited to depth 4", async () => {
    const { ws, f } = await setup();
    let leaf = await ws.openFile(f("a.md"));
    const dirs = ["vertical", "horizontal", "vertical", "horizontal"] as const;
    const results: (boolean)[] = [];
    for (const d of dirs) {
      const next = ws.splitLeaf(leaf, d);
      results.push(next !== null);
      if (next) leaf = next;
    }
    // root(vertical,1) -> horizontal nest (2) -> vertical nest (3) -> horizontal nest (4) is the last allowed
    expect(results).toEqual([true, true, true, true]);
    expect(ws.splitLeaf(leaf, "vertical")).toBeNull();
    const depth = (n: unknown): number => (n instanceof WorkspaceSplit ? 1 + Math.max(...n.children.map(depth)) : 0);
    expect(depth(ws.rootSplit)).toBeLessThanOrEqual(4);
  });

  it("closing a pane collapses empty groups and single-child splits, transferring the active leaf", async () => {
    const { ws, f } = await setup();
    const l1 = await ws.openFile(f("a.md"));
    const l2 = ws.splitLeaf(l1, "vertical")!;
    const l3 = ws.splitLeaf(l2, "horizontal")!;
    await ws.closeLeaf(l3);
    // the horizontal nest collapsed back into a flat two-pane row
    expect(ws.rootSplit.children.every((c) => c instanceof WorkspaceTabs)).toBe(true);
    expect(ws.rootSplit.children.length).toBe(2);
    expect(ws.activeLeaf).toBe(l2);
    await ws.closeLeaf(l2);
    expect(ws.rootSplit.children.length).toBe(1);
    expect(ws.rootSplit.sizes).toEqual([1]);
    expect(ws.activeLeaf).toBe(l1);
    expect(ws.activeTabs.children).toContain(l1);
  });

  it("closing the last leaf of the only pane keeps the empty pane", async () => {
    const { ws, f } = await setup();
    const l1 = await ws.openFile(f("a.md"));
    await ws.closeLeaf(l1);
    expect(ws.getTabGroups().length).toBe(1);
    expect(ws.activeLeaf).toBeNull();
  });

  it("installTree builds splits, defers non-visible tabs and activates the requested leaf", async () => {
    const { ws, f, buffers } = await setup();
    await ws.installTree(
      {
        kind: "split",
        direction: "vertical",
        sizes: [0.3, 0.7],
        children: [
          { kind: "tabs", activeIndex: 0, leaves: [{ id: "x", file: f("a.md"), mode: "reading" }, { id: "y", file: f("b.md"), mode: "live" }] },
          { kind: "tabs", activeIndex: 0, leaves: [{ id: "z", file: f("sub/c.md"), mode: "source", selection: { anchor: 1, head: 2 } }] },
        ],
      },
      "z",
    );
    expect(ws.rootSplit.sizes).toEqual([0.3, 0.7]);
    expect(ws.getLeaves().length).toBe(3);
    expect(ws.activeLeaf?.file).toBe(f("sub/c.md"));
    expect(buffers.has("a.md")).toBe(true);
    expect(buffers.has("sub/c.md")).toBe(true);
    expect(buffers.has("b.md")).toBe(false); // hidden tab: not loaded yet
    const hidden = ws.getLeaves().find((l) => l.file === f("b.md"))!;
    expect(hidden.getViewState()).toEqual({ type: "markdown", path: "b.md", mode: "live" });
    ws.setActiveLeaf(hidden);
    await ws.materialize(hidden);
    expect(buffers.has("b.md")).toBe(true);
    const md = ws.getLeaves().find((l) => l.file === f("a.md"))!.view as MarkdownViewModel;
    expect(md.mode).toBe("reading");
    expect(ws.layoutReady).toBe(true);
  });
});
