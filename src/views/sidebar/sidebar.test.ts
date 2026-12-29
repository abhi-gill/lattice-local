import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { FakeBackend } from "../../model/testing-backend";
import { createServices } from "../../app/services";
import { CommandRegistry } from "../../app/CommandRegistry";
import Sidebar from "./Sidebar.svelte";
import Dummy from "./testing/Dummy.svelte";
import { clearSidebarViews, getSidebarViews, registerSidebarView } from "./registry";
import { registerCoreSidebarViews, registerSidebarCommands } from "./registrations";

let app: ReturnType<typeof mount> | undefined;
const settle = async () => {
  for (let i = 0; i < 6; i++) await tick();
  flushSync();
};

function fakeKv(initial: Record<string, string> = {}) {
  const store = new Map(Object.entries(initial));
  return {
    store,
    kv: {
      get: vi.fn(async (k: string) => store.get(k) ?? null),
      set: vi.fn(async (k: string, v: string) => {
        store.set(k, v);
      }),
    },
  };
}

beforeEach(() => clearSidebarViews());
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

async function render(initial: Record<string, string> = {}) {
  const services = createServices(new FakeBackend({ "a.md": "x" }));
  const { kv, store } = fakeKv(initial);
  app = mount(Sidebar, { target: document.body, props: { side: "right", services, vaultId: "v", state: kv } });
  await settle();
  return { kv, store };
}

const tabs = () => [...document.querySelectorAll<HTMLElement>('[role="tab"]')];
const panel = () => document.querySelector('[role="tabpanel"]')?.textContent?.trim();

describe("sidebar registry", () => {
  it("orders by order then registration and filters by side", () => {
    registerSidebarView({ id: "b", title: "B", side: "right", order: 2, component: Dummy });
    registerSidebarView({ id: "a", title: "A", side: "right", order: 1, component: Dummy });
    registerSidebarView({ id: "c", title: "C", side: "right", component: Dummy });
    registerSidebarView({ id: "l", title: "L", side: "left", component: Dummy });
    expect(getSidebarViews("right").map((v) => v.id)).toEqual(["a", "b", "c"]);
    expect(getSidebarViews("left").map((v) => v.id)).toEqual(["l"]);
  });

  it("replaces a duplicate id", () => {
    registerSidebarView({ id: "a", title: "One", side: "right", component: Dummy });
    registerSidebarView({ id: "a", title: "Two", side: "right", component: Dummy });
    expect(getSidebarViews("right").map((v) => v.title)).toEqual(["Two"]);
  });

  it("core registration puts the explorer first, then search, tags, bookmarks, on the left", () => {
    registerCoreSidebarViews();
    expect(getSidebarViews("left").map((v) => v.id)).toEqual(["file-explorer", "search", "tags", "bookmarks"]);
  });
});

describe("Sidebar.svelte", () => {
  beforeEach(() => {
    registerSidebarView({ id: "one", title: "One", side: "right", order: 1, component: Dummy });
    registerSidebarView({ id: "two", title: "Two", side: "right", order: 2, component: Dummy });
  });

  it("renders tabs and shows the first panel", async () => {
    await render();
    expect(tabs().map((t) => t.textContent)).toEqual(["One", "Two"]);
    expect(tabs()[0]!.getAttribute("aria-selected")).toBe("true");
    expect(panel()).toBe("panel:right");
  });

  it("switches tabs on click and persists the choice", async () => {
    const { kv } = await render();
    tabs()[1]!.click();
    await settle();
    expect(tabs()[1]!.getAttribute("aria-selected")).toBe("true");
    expect(kv.set).toHaveBeenCalledWith("ui:sidebar-active:right", "two");
  });

  it("restores the persisted tab", async () => {
    await render({ "ui:sidebar-active:right": "two" });
    expect(tabs()[1]!.getAttribute("aria-selected")).toBe("true");
  });

  it("ignores a persisted tab that no longer exists", async () => {
    await render({ "ui:sidebar-active:right": "gone" });
    expect(tabs()[0]!.getAttribute("aria-selected")).toBe("true");
  });

  it("arrow keys move between tabs", async () => {
    await render();
    tabs()[0]!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true }));
    await settle();
    expect(tabs()[1]!.getAttribute("aria-selected")).toBe("true");
    tabs()[1]!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true, cancelable: true }));
    await settle();
    expect(tabs()[0]!.getAttribute("aria-selected")).toBe("true");
  });
});

describe("sidebar commands", () => {
  it("registers both toggles and runs them", () => {
    const commands = new CommandRegistry();
    const toggle = vi.fn();
    registerSidebarCommands(commands, toggle);
    expect(commands.findCommand("app:toggle-left-sidebar")).toBeDefined();
    commands.executeCommandById("app:toggle-right-sidebar");
    expect(toggle).toHaveBeenCalledWith("right");
  });
});
