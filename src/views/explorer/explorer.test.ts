import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { FakeBackend } from "../../model/testing-backend";
import { createServices } from "../../app/services";
import Explorer from "./Explorer.svelte";
import type { StateKV } from "./tree-model";

let app: ReturnType<typeof mount> | undefined;

async function settle() {
  for (let i = 0; i < 6; i++) await tick();
  flushSync();
}

function fakeKv(initial: Record<string, string> = {}) {
  const store = new Map(Object.entries(initial));
  const kv: StateKV & { set: ReturnType<typeof vi.fn> } = {
    get: vi.fn(async (k: string) => store.get(k) ?? null),
    set: vi.fn(async (k: string, v: string) => {
      store.set(k, v);
    }),
  };
  return { kv, store };
}

async function setup(files: Record<string, string>, kvInitial: Record<string, string> = {}) {
  const backend = new FakeBackend(files);
  const services = createServices(backend);
  await services.vault.load();
  const { kv, store } = fakeKv(kvInitial);
  app = mount(Explorer, { target: document.body, props: { services, vaultId: "v1", state: kv } });
  await settle();
  return { backend, services, kv, store };
}

const items = () => [...document.querySelectorAll<HTMLElement>('[role="treeitem"]')];
const names = () => items().map((e) => e.querySelector(".name")?.textContent);
const item = (name: string) => items().find((e) => e.querySelector(".name")?.textContent === name)!;
const click = async (el: HTMLElement) => {
  el.click();
  await settle();
};
const rightClick = async (el: HTMLElement) => {
  el.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 10, clientY: 10 }));
  await settle();
};
const menuItem = (label: string) =>
  [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find((e) => e.textContent === label)!;
const key = async (el: HTMLElement, k: string) => {
  el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
  await settle();
};

const FILES = {
  "Notes/Alpha.md": "alpha",
  "Notes/Beta.md": "beta",
  "Inbox/Todo.md": "todo",
  "Archive/Old.md": "old",
  "readme.md": "readme",
};

beforeEach(() => {
  document.body.replaceChildren();
});

afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  vi.useRealTimers();
});

describe("Explorer rendering", () => {
  it("renders three folders (sorted, with icons) before files, collapsed", async () => {
    await setup(FILES);
    expect(names()).toEqual(["Archive", "Inbox", "Notes", "readme.md"]);
    expect(document.querySelectorAll('[data-testid="folder-icon"]').length).toBe(3);
    expect(item("Notes").getAttribute("aria-expanded")).toBe("false");
  });

  it("expands a folder on click and shows the children indented", async () => {
    await setup(FILES);
    await click(item("Notes"));
    expect(names()).toEqual(["Archive", "Inbox", "Notes", "Alpha.md", "Beta.md", "readme.md"]);
    expect(item("Alpha.md").getAttribute("aria-level")).toBe("2");
    expect(item("Notes").getAttribute("aria-expanded")).toBe("true");
  });

  it("renders hostile file names as text, never as markup", async () => {
    await setup({ "<img src=x onerror=alert(1)>.md": "x" });
    expect(document.querySelector("img")).toBeNull();
    expect(names()[0]).toBe("<img src=x onerror=alert(1)>.md");
  });

  it("only renders a window of rows for 5,000 files", async () => {
    const big: Record<string, string> = {};
    for (let i = 0; i < 5000; i++) big[`f${String(i).padStart(4, "0")}.md`] = "";
    const spy = vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(480);
    try {
      await setup(big);
      const rendered = items().length;
      expect(rendered).toBeGreaterThan(0);
      expect(rendered).toBeLessThanOrEqual(480 / 24 + 2 * 8 + 1);
    } finally {
      spy.mockRestore();
    }
  });
});

describe("Explorer opening and highlight", () => {
  it("opens a leaf when a file row is clicked and highlights it", async () => {
    const { services } = await setup(FILES);
    await click(item("Notes"));
    await click(item("Alpha.md"));
    expect(services.workspace.getActiveFile()?.path).toBe("Notes/Alpha.md");
    expect(item("Alpha.md").getAttribute("aria-selected")).toBe("true");
    expect(item("Beta.md").getAttribute("aria-selected")).toBe("false");
  });
});

describe("Explorer tabs", () => {
  it("plain click reuses the tab; ctrl-click opens a new one", async () => {
    const { services } = await setup(FILES);
    await click(item("Notes"));
    await click(item("Alpha.md"));
    await click(item("Beta.md"));
    expect(services.workspace.getLeaves().length).toBe(1);
    item("Alpha.md").dispatchEvent(new MouseEvent("click", { bubbles: true, ctrlKey: true }));
    await settle();
    expect(services.workspace.getLeaves().length).toBe(2);
  });
});

describe("Explorer persistence", () => {
  it("saves the expanded set to the KV debounced by 300 ms", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const { kv } = await setup(FILES);
    await click(item("Notes"));
    await click(item("Inbox"));
    expect(kv.set).not.toHaveBeenCalled();
    vi.advanceTimersByTime(300);
    expect(kv.set).toHaveBeenCalledTimes(1);
    expect(kv.set).toHaveBeenCalledWith("explorer:expanded:v1", JSON.stringify(["Inbox", "Notes"]));
  });

  it("restores the expanded set from the KV on mount", async () => {
    await setup(FILES, { "explorer:expanded:v1": JSON.stringify(["Notes"]) });
    expect(names()).toContain("Alpha.md");
    expect(names()).not.toContain("Todo.md");
  });

  it("ignores a corrupt persisted value", async () => {
    await setup(FILES, { "explorer:expanded:v1": "{nope" });
    expect(names()).toEqual(["Archive", "Inbox", "Notes", "readme.md"]);
  });
});

describe("Explorer keyboard", () => {
  it("Down/Right/Enter drive focus, expand and open", async () => {
    const { services } = await setup(FILES);
    const tree = document.querySelector<HTMLElement>(".lattice-explorer-scroll")!;
    await key(tree, "ArrowDown"); // focus row 0 (initial focus index is 0 -> moves to 1)
    expect(document.activeElement).toBe(item("Inbox"));
    await key(item("Inbox"), "ArrowDown");
    expect(document.activeElement).toBe(item("Notes"));
    await key(item("Notes"), "ArrowRight");
    expect(item("Notes").getAttribute("aria-expanded")).toBe("true");
    await key(item("Notes"), "ArrowRight");
    expect(document.activeElement).toBe(item("Alpha.md"));
    await key(item("Alpha.md"), "Enter");
    expect(services.workspace.getActiveFile()?.path).toBe("Notes/Alpha.md");
    await key(item("Alpha.md"), "ArrowLeft");
    expect(document.activeElement).toBe(item("Notes"));
    await key(item("Notes"), "ArrowLeft");
    expect(item("Notes").getAttribute("aria-expanded")).toBe("false");
  });
});

describe("Explorer file operations", () => {
  it("New note creates Untitled.md in the folder and opens it; next is Untitled 1.md", async () => {
    const { services, backend } = await setup(FILES);
    await rightClick(item("Inbox"));
    await click(menuItem("New note"));
    expect(backend.calls).toContain("create:Inbox/Untitled.md");
    expect(services.workspace.getActiveFile()?.path).toBe("Inbox/Untitled.md");
    await rightClick(item("Inbox"));
    await click(menuItem("New note"));
    expect(services.workspace.getActiveFile()?.path).toBe("Inbox/Untitled 1.md");
  });

  it("has no Rename item", async () => {
    await setup(FILES);
    await rightClick(item("readme.md"));
    expect([...document.querySelectorAll('[role="menuitem"]')].map((e) => e.textContent)).toEqual([
      "New note",
      "New folder",
      "Add to bookmarks",
      "Delete",
    ]);
  });

  it("New folder uses an inline name row and validates the name", async () => {
    const { backend, services } = await setup(FILES);
    await rightClick(item("Notes"));
    await click(menuItem("New folder"));
    const input = document.querySelector<HTMLInputElement>('input[aria-label="New folder name"]')!;
    expect(input).toBeTruthy();
    input.value = "../evil";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    await key(input, "Enter");
    expect(backend.calls.some((c) => c.startsWith("mkdir:"))).toBe(false);
    expect(document.querySelector('[role="alert"]')).toBeTruthy();
    input.value = "Sub";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    await key(input, "Enter");
    expect(backend.calls).toContain("mkdir:Notes/Sub");
    expect(services.vault.getFolderByPath("Notes/Sub")).not.toBeNull();
    expect(document.querySelector('input[aria-label="New folder name"]')).toBeNull();
  });

  it("Delete asks for confirmation; Cancel keeps the file", async () => {
    const { backend } = await setup(FILES);
    await click(item("Inbox"));
    await rightClick(item("Todo.md"));
    await click(menuItem("Delete"));
    const dialog = document.querySelector('[role="dialog"]')!;
    expect(dialog.textContent).toContain("Move 'Todo.md' to trash?");
    await click([...dialog.querySelectorAll("button")].find((b) => b.textContent === "Cancel")!);
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    expect(backend.calls.some((c) => c.startsWith("trash:"))).toBe(false);
    expect(names()).toContain("Todo.md");
  });

  it("confirming trashes the file, closes its tab and removes the row", async () => {
    const { backend, services } = await setup(FILES);
    await click(item("Inbox"));
    await click(item("Todo.md"));
    expect(services.workspace.getLeaves().length).toBe(1);
    await rightClick(item("Todo.md"));
    await click(menuItem("Delete"));
    await click([...document.querySelectorAll<HTMLElement>('[role="dialog"] button')].find((b) => b.textContent === "Move to trash")!);
    expect(backend.calls).toContain("trash:Inbox/Todo.md");
    expect(services.workspace.getLeaves().length).toBe(0);
    expect(names()).not.toContain("Todo.md");
  });

  it("folder delete mentions the child count", async () => {
    await setup(FILES);
    await rightClick(item("Notes"));
    await click(menuItem("Delete"));
    expect(document.querySelector('[role="dialog"]')!.textContent).toContain("Move 'Notes' and its 2 items to trash?");
  });
});
