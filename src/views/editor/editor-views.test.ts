import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { FakeBackend } from "../../model/testing-backend";
import { createServices, type Services } from "../../app/services";
import { CMEditorAdapter } from "../../editor/editor-adapter";
import { LARGE_FILE_CHARS } from "../../app/BufferStore";
import type { SaveController } from "../../editor/save";
import ConflictBanner from "./ConflictBanner.svelte";
import MarkdownView from "./MarkdownView.svelte";
import ReadOnlyBanner from "./ReadOnlyBanner.svelte";
import UnsupportedView from "./UnsupportedView.svelte";
import WorkspaceView from "./WorkspaceView.svelte";
import { UnsupportedViewModel } from "../../app/Workspace";

let app: ReturnType<typeof mount> | undefined;
const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;

async function settle() {
  for (let i = 0; i < 5; i++) await tick();
  flushSync();
}

async function setup(files: Record<string, string>) {
  const backend = new FakeBackend(files);
  const services = createServices(backend);
  await services.vault.load();
  return { backend, services };
}

async function mountLeaf(services: Services, path: string) {
  const leaf = await services.workspace.openFile(services.vault.getFileByPath(path)!);
  app = mount(MarkdownView, { target: document.body, props: { leaf, services } });
  await settle();
  return leaf;
}

beforeEach(() => {
  document.body.replaceChildren();
});

afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  vi.useRealTimers();
});

describe("ConflictBanner", () => {
  it("wires the three buttons to the controller", async () => {
    const c = {
      reloadFromDisk: vi.fn().mockResolvedValue(undefined),
      keepMine: vi.fn().mockResolvedValue(undefined),
      saveAsCopy: vi.fn().mockResolvedValue({ sha256: "x" }),
    };
    app = mount(ConflictBanner, {
      target: document.body,
      props: { controller: c as unknown as SaveController, path: "dir/note.md" },
    });
    expect(q("conflict-banner")!.textContent).toContain("This file changed on disk.");
    q("conflict-reload")!.click();
    await settle();
    q("conflict-keep")!.click();
    await settle();
    q("conflict-copy")!.click();
    await settle();
    expect(c.reloadFromDisk).toHaveBeenCalledTimes(1);
    expect(c.keepMine).toHaveBeenCalledTimes(1);
    expect(c.saveAsCopy).toHaveBeenCalledWith("dir/note (conflict copy).md");
  });

  it("disables buttons while an action is in flight", async () => {
    const c = { reloadFromDisk: vi.fn(() => new Promise<void>(() => {})), keepMine: vi.fn(), saveAsCopy: vi.fn() };
    app = mount(ConflictBanner, {
      target: document.body,
      props: { controller: c as unknown as SaveController, path: "n.md" },
    });
    q("conflict-reload")!.click();
    await settle();
    expect((q("conflict-keep") as HTMLButtonElement).disabled).toBe(true);
    q("conflict-keep")!.click();
    expect(c.keepMine).not.toHaveBeenCalled();
  });
});

describe("ReadOnlyBanner and UnsupportedView", () => {
  it("shows the read-only reason and the large-file text", () => {
    app = mount(ReadOnlyBanner, { target: document.body, props: { reason: "mixed line endings" } });
    expect(q("readonly-banner")!.textContent).toContain("mixed line endings");
    unmount(app);
    app = mount(ReadOnlyBanner, { target: document.body, props: { reason: "large file" } });
    expect(q("readonly-banner")!.textContent).toBe("Large file: opened read-only");
  });

  it("renders a placeholder for .canvas with the name as text", async () => {
    const { services } = await setup({ "<img src=x>.canvas": "{}" });
    const file = services.vault.getFileByPath("<img src=x>.canvas")!;
    app = mount(UnsupportedView, { target: document.body, props: { view: new UnsupportedViewModel(file) } });
    expect(q("unsupported-view")!.textContent).toContain("not supported yet");
    expect(q("unsupported-view")!.textContent).toContain("<img src=x>.canvas");
    expect(q("unsupported-view")!.querySelector("img")).toBeNull();
  });
});

describe("MarkdownView", () => {
  it("mounts a note, opening never writes, and a typed edit autosaves after 2 s", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const { services, backend } = await setup({ "a.md": "alpha\nbeta\n" });
    const leaf = await mountLeaf(services, "a.md");
    expect(document.querySelector(".cm-content")).not.toBeNull();
    await vi.advanceTimersByTimeAsync(5000);
    expect(backend.count("write:")).toBe(0);

    const entry = services.bufferStore.peek("a.md")!;
    const ed = new CMEditorAdapter(entry.view!);
    ed.replaceRange("X\n", { line: 0, ch: 0 });
    expect(entry.save.state).toBe("dirty");
    await vi.advanceTimersByTimeAsync(1999);
    expect(backend.count("write:")).toBe(0);
    await vi.advanceTimersByTimeAsync(2);
    expect(backend.count("write:")).toBe(1);
    expect(backend.files.get("a.md")!.text).toBe("X\nalpha\nbeta\n");
    expect(leaf.file!.path).toBe("a.md");
  });

  it("selection-only transactions do not schedule a save", async () => {
    const { services, backend } = await setup({ "a.md": "alpha\n" });
    await mountLeaf(services, "a.md");
    const entry = services.bufferStore.peek("a.md")!;
    entry.view!.dispatch({ selection: { anchor: 3 } });
    expect(entry.save.state).toBe("clean");
    expect(backend.count("write:")).toBe(0);
  });

  it("shows the conflict banner on a stale sha", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const { services, backend } = await setup({ "a.md": "alpha\n" });
    await mountLeaf(services, "a.md");
    const entry = services.bufferStore.peek("a.md")!;
    new CMEditorAdapter(entry.view!).replaceRange("Z", { line: 0, ch: 0 });
    backend.externalWrite("a.md", "changed elsewhere\n");
    await vi.advanceTimersByTimeAsync(2100);
    await settle();
    expect(entry.save.state).toBe("conflict");
    expect(q("conflict-banner")).not.toBeNull();
  });

  it("shows the read-only banner for mixed line endings and blocks editing", async () => {
    const { services, backend } = await setup({ "m.md": "a\n" });
    const orig = backend.read.bind(backend);
    backend.read = async (p) => ({ ...(await orig(p)), eol: "mixed" });
    await mountLeaf(services, "m.md");
    expect(q("readonly-banner")!.textContent).toContain("mixed line endings");
    expect(services.bufferStore.peek("m.md")!.view!.state.readOnly).toBe(true);
  });

  it("opens very large notes read-only", async () => {
    const { services } = await setup({ "big.md": "x".repeat(LARGE_FILE_CHARS + 1) });
    await mountLeaf(services, "big.md");
    expect(q("readonly-banner")!.textContent).toBe("Large file: opened read-only");
    expect(services.bufferStore.peek("big.md")!.view!.state.readOnly).toBe(true);
  });

  it("destroy stores state back, detaches the view and flushes", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const { services, backend } = await setup({ "a.md": "alpha\n" });
    await mountLeaf(services, "a.md");
    const entry = services.bufferStore.peek("a.md")!;
    new CMEditorAdapter(entry.view!).replaceRange("Q", { line: 0, ch: 0 });
    unmount(app!);
    app = undefined;
    await vi.advanceTimersByTimeAsync(0);
    expect(entry.view).toBeNull();
    expect(entry.state.doc.toString()).toBe("Qalpha\n");
    expect(backend.files.get("a.md")!.text).toBe("Qalpha\n");
  });
});

async function mountWs(files: Record<string, string>, open: string[]) {
  const ctx = await setup(files);
  for (const p of open) {
    await ctx.services.workspace.openFile(ctx.services.vault.getFileByPath(p)!, { newLeaf: true });
  }
  app = mount(WorkspaceView, { target: document.body, props: { services: ctx.services } });
  await settle();
  return ctx;
}

describe("WorkspaceView tabs", () => {
  const tabs = () => [...document.querySelectorAll('[data-testid="tab"]')] as HTMLElement[];

  it("shows the empty state with no leaves", async () => {
    await mountWs({ "a.md": "a\n" }, []);
    expect(q("workspace-empty")!.textContent).toContain("Open a note from the file explorer");
    expect(tabs().length).toBe(0);
  });

  it("tab click switches the shown note without writing", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const { backend, services } = await mountWs({ "a.md": "alpha\n", "b.md": "beta\n" }, ["a.md", "b.md"]);
    expect(tabs().length).toBe(2);
    expect(document.querySelector(".cm-content")!.textContent).toContain("beta");
    tabs()[0]!.click();
    await settle();
    expect(document.querySelector(".cm-content")!.textContent).toContain("alpha");
    expect(services.workspace.getActiveFile()!.path).toBe("a.md");
    await vi.advanceTimersByTimeAsync(5000);
    expect(backend.count("write:")).toBe(0);
  });

  it("keeps unsaved edits and undo history across a tab switch", async () => {
    const { services } = await mountWs({ "a.md": "alpha\n", "b.md": "beta\n" }, ["a.md", "b.md"]);
    tabs()[0]!.click();
    await settle();
    new CMEditorAdapter(services.bufferStore.peek("a.md")!.view!).replaceRange("Z", { line: 0, ch: 0 });
    tabs()[1]!.click();
    await settle();
    tabs()[0]!.click();
    await settle();
    expect(document.querySelector(".cm-content")!.textContent).toContain("Zalpha");
  });

  it("closing a tab flushes a dirty buffer first", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const { backend, services } = await mountWs({ "a.md": "alpha\n" }, ["a.md"]);
    new CMEditorAdapter(services.bufferStore.peek("a.md")!.view!).replaceRange("Z", { line: 0, ch: 0 });
    (document.querySelector('[data-testid="tab-close"]') as HTMLElement).click();
    await vi.advanceTimersByTimeAsync(0);
    await settle();
    expect(backend.files.get("a.md")!.text).toBe("Zalpha\n");
    expect(tabs().length).toBe(0);
    expect(q("workspace-empty")).not.toBeNull();
  });

  it("Mod+W closes the active tab and Ctrl+Tab cycles", async () => {
    const { services } = await mountWs({ "a.md": "a\n", "b.md": "b\n" }, ["a.md", "b.md"]);
    const root = q("workspace-view")!;
    root.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", ctrlKey: true, bubbles: true }));
    await settle();
    expect(services.workspace.getActiveFile()!.path).toBe("a.md");
    root.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", ctrlKey: true, shiftKey: true, bubbles: true }));
    await settle();
    expect(services.workspace.getActiveFile()!.path).toBe("b.md");
    root.dispatchEvent(new KeyboardEvent("keydown", { key: "w", metaKey: true, bubbles: true }));
    await settle();
    expect(services.workspace.getLeaves().length).toBe(1);
  });

  it("dirty marker appears after an edit and clears after the debounce save", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const { services } = await mountWs({ "a.md": "alpha\n" }, ["a.md"]);
    expect(q("tab-dirty")).toBeNull();
    new CMEditorAdapter(services.bufferStore.peek("a.md")!.view!).replaceRange("Z", { line: 0, ch: 0 });
    await settle();
    expect(q("tab-dirty")).not.toBeNull();
    await vi.advanceTimersByTimeAsync(2100);
    await settle();
    expect(q("tab-dirty")).toBeNull();
  });

  it("renders the unsupported placeholder for a .canvas leaf", async () => {
    await mountWs({ "c.canvas": "{}" }, ["c.canvas"]);
    expect(q("unsupported-view")).not.toBeNull();
  });
});

describe("WorkspaceView splits and reading view", () => {
  it("split right renders two panes with two editors that mirror edits; reading toggle locks one", async () => {
    const { services } = await mountWs({ "a.md": "alpha\n" }, ["a.md"]);
    q("split-right")!.click();
    await settle();
    expect(document.querySelectorAll('[data-testid="pane"]').length).toBe(2);
    const eds = document.querySelectorAll(".cm-editor");
    expect(eds.length).toBe(2);
    new CMEditorAdapter(services.bufferStore.peek("a.md")!.view!).replaceRange("Z", { line: 0, ch: 0 });
    await settle();
    const texts = [...document.querySelectorAll(".cm-content")].map((e) => e.textContent);
    expect(texts).toEqual(["Zalpha", "Zalpha"]);
    // reading toggle on the active (right) pane only
    (document.querySelectorAll('[data-testid="reading-toggle"]')[1] as HTMLElement).click();
    await settle();
    expect(services.workspace.activeLeaf!.view).toMatchObject({ mode: "reading" });
    const other = services.workspace.getLeaves().find((l) => l !== services.workspace.activeLeaf)!;
    expect(other.view).toMatchObject({ mode: "live" });
    // The reading pane hides its Properties panel; the live pane keeps it.
    expect(document.querySelectorAll(".lattice-editor-host").length).toBe(2);
    expect(document.querySelectorAll(".lattice-properties").length).toBeLessThanOrEqual(1);
    expect(document.querySelectorAll(".cm-content[contenteditable=\"false\"]").length).toBe(1);
  });

  it("closing one pane collapses the split back to a single editor", async () => {
    const { services } = await mountWs({ "a.md": "alpha\n" }, ["a.md"]);
    q("split-down")!.click();
    await settle();
    expect(document.querySelectorAll(".cm-editor").length).toBe(2);
    await services.workspace.closeLeaf(services.workspace.activeLeaf!);
    await settle();
    expect(document.querySelectorAll(".cm-editor").length).toBe(1);
    expect(document.querySelectorAll('[data-testid="split"]').length).toBe(1);
  });
});
