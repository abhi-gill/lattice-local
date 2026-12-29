// Task 2 (05-12): the Workspace view-type registry, ItemView/TextFileView hosting + new events.
import type { App } from "obsidian";
import { afterEach, describe, expect, it } from "vitest";
import { BufferStore } from "../../app/BufferStore";
import { Workspace } from "../../app/Workspace";
import { Vault } from "../../model/Vault";
import { FakeBackend } from "../../model/testing-backend";
import { ItemView, TextFileView } from "./view";
import { WorkspaceFacade } from "./workspace-facade";

const flush = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

async function setup() {
  const backend = new FakeBackend({ "a.md": "alpha\n", "note.tst": "custom-data\n" });
  const vault = new Vault(backend);
  await vault.load();
  const buffers = new BufferStore(vault, () => []);
  const ws = new Workspace(vault, buffers);
  // Minimal App facade: a hosted TextFileView bridges to vault.read / vault.modify (sha/WriteLog).
  const app = {
    vault: {
      read: (f: Parameters<Vault["read"]>[0]) => vault.read(f),
      modify: (f: Parameters<Vault["modify"]>[0], d: string) => vault.modify(f, d),
    },
  } as unknown as App;
  const facade = new WorkspaceFacade(ws, app);
  const f = (p: string) => vault.getFileByPath(p)!;
  return { vault, ws, facade, f };
}

/** Synthetic sidebar ItemView fixture (05-03 shape). */
class SampleItemView extends ItemView {
  opened = false;
  closed = false;
  getViewType(): string {
    return "sample-view";
  }
  getDisplayText(): string {
    return "Sample";
  }
  override async onOpen(): Promise<void> {
    this.opened = true;
    this.contentEl.textContent = "hello from plugin view";
  }
  override async onClose(): Promise<void> {
    this.closed = true;
  }
}

/** Synthetic text-file-view fixture (05-03 shape). */
class SampleTextView extends TextFileView {
  content = "";
  getViewType(): string {
    return "tst-view";
  }
  getViewData(): string {
    return this.content;
  }
  setViewData(data: string): void {
    this.content = data;
  }
  clear(): void {
    this.content = "";
  }
}

afterEach(() => {
  // nothing global to clean (each setup builds its own workspace)
});

describe("Workspace view-type registry (Pattern 5)", () => {
  it("registerView + setViewState instantiates the plugin ItemView; leaf.view IS that instance", async () => {
    const { facade } = await setup();
    const dispose = facade.registerView("sample-view", (leaf) => new SampleItemView(leaf));
    const leaf = facade.getRightLeaf(false);
    await leaf.setViewState({ type: "sample-view" });
    const leaves = facade.getLeavesOfType("sample-view");
    expect(leaves).toHaveLength(1);
    expect(leaves[0]!.view).toBeInstanceOf(SampleItemView);
    await flush();
    expect((leaves[0]!.view as SampleItemView).opened).toBe(true);
    // unregister -> the type is gone
    dispose();
    expect(facade.workspace.hasViewType("sample-view")).toBe(false);
  });

  it("a plugin ItemView becomes a right-sidebar tab (getRightLeaf / revealLeaf / iterateAllLeaves)", async () => {
    const { facade, ws } = await setup();
    facade.registerView("sample-view", (leaf) => new SampleItemView(leaf));
    const leaf = facade.getRightLeaf(false);
    await leaf.setViewState({ type: "sample-view", active: true });
    expect(ws.rightSidebar.children).toContain(leaf);
    await facade.revealLeaf(leaf);
    expect(ws.rightSidebar.activeIndex).toBe(ws.rightSidebar.children.indexOf(leaf));
    let count = 0;
    facade.iterateAllLeaves(() => count++);
    expect(count).toBeGreaterThanOrEqual(1);
  });

  it("registerExtensions makes openFile pick the plugin view for a .tst file (instead of Unsupported)", async () => {
    const { facade, ws, f } = await setup();
    facade.registerView("tst-view", (leaf) => new SampleTextView(leaf));
    facade.registerExtensions(["tst"], "tst-view");
    const leaf = await ws.openFile(f("note.tst"));
    expect(leaf.view).toBeInstanceOf(SampleTextView);
    await flush();
    // TextFileView.onLoadFile bridged the file through vault.read
    expect((leaf.view as SampleTextView).content).toBe("custom-data\n");
  });

  it("TextFileView.save bridges to vault.modify with the existing conflict model", async () => {
    const { facade, ws, vault, f } = await setup();
    facade.registerView("tst-view", (leaf) => new SampleTextView(leaf));
    facade.registerExtensions([".tst"], "tst-view"); // leading dot tolerated
    const leaf = await ws.openFile(f("note.tst"));
    await flush();
    const view = leaf.view as SampleTextView;
    view.content = "edited by plugin\n";
    await view.save();
    expect(await vault.read(f("note.tst"))).toBe("edited by plugin\n");
  });

  it("requestSave debounces (does not write synchronously)", async () => {
    const { facade, ws, vault, f } = await setup();
    facade.registerView("tst-view", (leaf) => new SampleTextView(leaf));
    facade.registerExtensions(["tst"], "tst-view");
    const leaf = await ws.openFile(f("note.tst"));
    await flush();
    const view = leaf.view as SampleTextView;
    view.content = "debounced\n";
    view.requestSave();
    // not written immediately
    expect(await vault.read(f("note.tst"))).toBe("custom-data\n");
  });
});

describe("Workspace events (new + existing)", () => {
  it("active-leaf-change fires on leaf switch", async () => {
    const { facade, ws, f } = await setup();
    const seen: unknown[] = [];
    facade.on("active-leaf-change", (leaf) => seen.push(leaf));
    await ws.openFile(f("a.md"));
    await ws.openFile(f("a.md"), { newLeaf: true });
    expect(seen.length).toBeGreaterThanOrEqual(2);
  });

  it("css-change / file-menu / editor-menu fire through the facade", async () => {
    const { facade, f } = await setup();
    let css = 0;
    let fm = 0;
    let em = 0;
    facade.on("css-change", () => css++);
    facade.on("file-menu", () => fm++);
    facade.on("editor-menu", () => em++);
    facade.triggerCssChange();
    facade.trigger("file-menu", {}, f("a.md"), "sidebar-context-menu");
    facade.trigger("editor-menu", {}, {}, {});
    expect(css).toBe(1);
    expect(fm).toBe(1);
    expect(em).toBe(1);
  });

  it("updateOptions is callable (delegates to the editor-fields reconfigure)", async () => {
    const { facade } = await setup();
    expect(() => facade.updateOptions()).not.toThrow();
  });

  it("exposes rootSplit and a null activeEditor when no editor is mounted", async () => {
    const { facade, ws } = await setup();
    expect(facade.rootSplit).toBe(ws.rootSplit);
    expect(facade.activeEditor).toBeNull();
  });
});
