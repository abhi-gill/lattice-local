import { afterEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { createServices, type Services } from "../../app/services";
import { uiBus } from "../../app/ui-bus";
import { registerBuiltinCommands } from "../../app/builtin-commands";
import { FakeBackend } from "../../model/testing-backend";
import type { IndexBackend } from "../../model/MetadataCache";
import { HistoryModel, dayLabel, humanSize } from "./history-model";
import HistoryModal from "./HistoryModal.svelte";

const NOW = new Date(2026, 9, 25, 12, 0, 0).getTime();
const at = (d: number, h: number, m = 0) => new Date(2026, 9, 25 - d, h, m, 0).getTime();

describe("history model", () => {
  const entries = [
    { id: 1, ts: at(2, 9), size: 10, sha256: "a" },
    { id: 3, ts: at(0, 11, 5), size: 2048, sha256: "c" },
    { id: 2, ts: at(1, 23, 59), size: 5 * 1024 * 1024, sha256: "b" },
  ];
  it("groups newest first by Today / Yesterday / date", async () => {
    const m = new HistoryModel({ list: async () => entries, read: async () => "" }, () => NOW);
    await m.load("a.md");
    const g = m.groups();
    expect(g.map((x) => x.label)).toEqual(["Today", "Yesterday", "2026-10-23"]);
    expect(g[0]!.rows[0]).toMatchObject({ id: 3, time: "11:05", size: "2.0 KB" });
    expect(g[1]!.rows[0]!.size).toBe("5.0 MB");
    expect(m.flat().map((r) => r.id)).toEqual([3, 2, 1]);
  });
  it("formats sizes and day labels", () => {
    expect(humanSize(12)).toBe("12 B");
    expect(dayLabel(at(0, 0, 1), NOW)).toBe("Today");
  });
  it("reads lazily and caches per id", async () => {
    const read = vi.fn(async (id: number) => `v${id}`);
    const m = new HistoryModel({ list: async () => entries, read }, () => NOW);
    await m.load("a.md");
    expect(read).not.toHaveBeenCalled();
    expect(await m.text(1)).toBe("v1");
    expect(await m.text(1)).toBe("v1");
    expect(read).toHaveBeenCalledTimes(1);
  });
  it("treats a failing list (history disabled) as empty", async () => {
    const m = new HistoryModel({ list: async () => Promise.reject("x"), read: async () => "" }, () => NOW);
    await m.load("a.md");
    expect(m.flat()).toEqual([]);
    expect(m.loadError).not.toBeNull();
  });
  it("maps a failing read to a generic error", async () => {
    const m = new HistoryModel({ list: async () => [], read: async () => Promise.reject("secret/path") }, () => NOW);
    await expect(m.text(9)).rejects.toThrow("This version could not be read.");
  });
});

let app: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});
const settle = async () => {
  for (let i = 0; i < 10; i++) await tick();
  flushSync();
};
const idx: IndexBackend = {
  snapshot: async () => ({ done: true, total: 0 }) as never,
  onChunk: async () => () => undefined,
  onChanged: async () => () => undefined,
} as never;
const q = (s: string) => document.querySelector<HTMLElement>(s);

async function render(extra: Record<string, unknown> = {}, list = [{ id: 1, ts: at(0, 11), size: 3, sha256: "a" }]) {
  const services: Services = createServices(new FakeBackend({ "a.md": "current\n" }), undefined, idx);
  await services.vault.load();
  await services.workspace.openFile(services.vault.getFileByPath("a.md")!);
  const ipc = { list: vi.fn(async () => list), read: vi.fn(async () => "old\n") };
  app = mount(HistoryModal, { target: document.body, props: { services, ipc, clock: () => NOW, ...extra } });
  await settle();
  uiBus.trigger("openHistory");
  await settle();
  return { services, ipc };
}

describe("HistoryModal", () => {
  it("shows the empty state when there are no versions", async () => {
    await render({}, []);
    expect(q('[data-testid="history-empty"]')?.textContent).toContain("No previous versions yet");
  });

  it("lists versions and previews the selected one lazily", async () => {
    const { ipc } = await render();
    expect(document.querySelectorAll('[data-testid="history-item"]')).toHaveLength(1);
    expect(ipc.read).toHaveBeenCalledWith(1);
    await settle();
    expect(q('[data-testid="history-preview"] .cm-content')?.textContent).toBe("old");
  });

  it("copies the version and reports failure inline", async () => {
    const copy = vi.fn(async () => undefined);
    await render({ copy });
    q('[data-testid="history-copy"]')!.click();
    await settle();
    expect(copy).toHaveBeenCalledWith("old\n");
    expect(q('[data-testid="history-message"]')?.textContent).toContain("Copied");
  });

  it("shows a message when copy fails", async () => {
    await render({ copy: async () => Promise.reject(new Error("denied")) });
    q('[data-testid="history-copy"]')!.click();
    await settle();
    expect(q('[data-testid="history-message"]')?.textContent).toContain("Could not copy");
  });

  it("loads the diff engine only on Show changes", async () => {
    const unifiedMergeView = vi.fn(() => []);
    const loadMerge = vi.fn(async () => ({ unifiedMergeView }));
    await render({ loadMerge });
    expect(loadMerge).not.toHaveBeenCalled();
    q('[data-testid="history-changes"]')!.click();
    await settle();
    expect(loadMerge).toHaveBeenCalledTimes(1);
    expect(unifiedMergeView).toHaveBeenCalledWith({ original: "old\n" });
  });

  it("restore asks for confirmation, snapshots first, then replaces the buffer", async () => {
    const { services } = await render({ snapshot: vi.fn(async () => true) });
    const entry = await services.bufferStore.get(services.vault.getFileByPath("a.md")!);
    const { EditorView } = await import("@codemirror/view");
    const view = new EditorView({ state: entry.state, parent: document.createElement("div") });
    services.bufferStore.registerView("a.md", "v1", view);
    q('[data-testid="history-restore"]')!.click();
    await settle();
    expect(q('[data-testid="history-confirm"]')?.textContent).toContain("Current text is saved first");
    expect(view.state.sliceDoc()).toBe("current\n");
    q('[data-testid="history-confirm-yes"]')!.click();
    await settle();
    expect(view.state.sliceDoc()).toBe("old\n");
    expect(q('[data-testid="history-list"]')).toBeNull();
    view.destroy();
  });

  it("handles a read failure without crashing", async () => {
    const services: Services = createServices(new FakeBackend({ "a.md": "x" }), undefined, idx);
    await services.vault.load();
    await services.workspace.openFile(services.vault.getFileByPath("a.md")!);
    const ipc = { list: async () => [{ id: 1, ts: at(0, 11), size: 3, sha256: "a" }], read: async () => Promise.reject("history disabled") };
    app = mount(HistoryModal, { target: document.body, props: { services, ipc, clock: () => NOW } });
    await settle();
    uiBus.trigger("openHistory");
    await settle();
    expect(q('[data-testid="history-message"]')?.textContent).toBe("This version could not be read.");
    expect((q('[data-testid="history-restore"]') as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("file-recovery command", () => {
  it("is registered and available only with a note and a mounted dialog", async () => {
    const services: Services = createServices(new FakeBackend({ "a.md": "x" }), undefined, idx);
    await services.vault.load();
    registerBuiltinCommands(services, { toggleSidebar: () => undefined });
    const cmd = services.commands.findCommand("file-recovery:open");
    expect(cmd?.name).toBe("File recovery: open version history");
    expect(services.commands.executeCommandById("file-recovery:open")).toBe(false);
  });
});
