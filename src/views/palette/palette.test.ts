import { afterEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { CommandRegistry } from "../../app/CommandRegistry";
import { FakeBackend } from "../../model/testing-backend";
import { createServices } from "../../app/services";
import { uiBus } from "../../app/ui-bus";
import Modal from "../Modal.svelte";
import CommandPalette from "./CommandPalette.svelte";
import {
  createPalette,
  paletteItems,
  parseRecent,
  pushRecent,
  toSegments,
  visibleRange,
  MAX_RECENT,
} from "./palette-model";

function registry() {
  const r = new CommandRegistry();
  r.addCommand({ id: "b", name: "Beta thing", callback: () => undefined });
  r.addCommand({ id: "a", name: "Alpha thing", hotkeys: [{ modifiers: ["Mod", "Shift"], key: "a" }], callback: () => undefined });
  r.addCommand({ id: "c", name: "Charlie split", callback: () => undefined });
  r.addCommand({ id: "x", name: "Hidden", checkCallback: () => false });
  return r;
}

describe("palette-model", () => {
  it("empty query: alphabetical, hidden commands omitted", () => {
    expect(paletteItems(registry(), [], "", "mac").map((i) => i.id)).toEqual(["a", "b", "c"]);
  });
  it("empty query: recents first in recency order", () => {
    expect(paletteItems(registry(), ["c", "b"], "", "mac").map((i) => i.id)).toEqual(["c", "b", "a"]);
  });
  it("fuzzy filters by name and never lists unavailable commands", () => {
    const ids = paletteItems(registry(), [], "thing", "mac").map((i) => i.id);
    expect(ids.sort()).toEqual(["a", "b"]);
    expect(paletteItems(registry(), [], "hidden", "mac")).toEqual([]);
  });
  it("fuzzy matches subsequences and ranks the better match first", () => {
    const r = new CommandRegistry();
    r.addCommand({ id: "1", name: "Toggle left sidebar", callback: () => undefined });
    r.addCommand({ id: "2", name: "Go to next tab", callback: () => undefined });
    const out = paletteItems(r, [], "nxt", "mac");
    expect(out[0]!.id).toBe("2");
  });
  it("produces highlight segments that rejoin to the name", () => {
    const [it0] = paletteItems(registry(), [], "alp", "mac");
    expect(it0!.segments.map((s) => s.text).join("")).toBe("Alpha thing");
    expect(it0!.segments[0]).toEqual({ text: "Alp", match: true });
  });
  it("toSegments keeps markup as plain text", () => {
    expect(toSegments("<b>x</b>", [0])).toEqual([
      { text: "<", match: true },
      { text: "b>x</b>", match: false },
    ]);
    expect(toSegments("abc", [])).toEqual([{ text: "abc", match: false }]);
  });
  it("formats hotkey hints per platform", () => {
    const a = (p: "mac" | "other") => paletteItems(registry(), [], "", p).find((i) => i.id === "a")!.hint;
    expect(a("mac")).toBe("⇧⌘A");
    expect(a("other")).toBe("Ctrl+Shift+A");
  });
  it("prepares once per open: items() reuses the snapshot across queries", () => {
    const p = createPalette(registry(), [], "mac");
    expect(p.items("a").length).toBeGreaterThan(0);
    expect(p.items("charlie")[0]!.id).toBe("c");
  });
  it("recent list helpers dedupe, cap and tolerate junk", () => {
    expect(pushRecent(["a", "b"], "b")).toEqual(["b", "a"]);
    let r: string[] = [];
    for (let i = 0; i < 15; i++) r = pushRecent(r, `c${i}`);
    expect(r.length).toBe(MAX_RECENT);
    expect(parseRecent("not json")).toEqual([]);
    expect(parseRecent('["a",1,"b"]')).toEqual(["a", "b"]);
    expect(parseRecent(null)).toEqual([]);
  });
  it("virtualizes only beyond 200 items with a 50-row window around the selection", () => {
    expect(visibleRange(200, 5)).toEqual({ start: 0, end: 200 });
    expect(visibleRange(500, 0)).toEqual({ start: 0, end: 50 });
    expect(visibleRange(500, 250)).toEqual({ start: 225, end: 275 });
    expect(visibleRange(500, 499)).toEqual({ start: 450, end: 500 });
  });
});

let app: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});
async function settle() {
  for (let i = 0; i < 6; i++) await tick();
  flushSync();
}

describe("CommandPalette component", () => {
  async function open(files: Record<string, string> = {}) {
    const services = createServices(new FakeBackend(files));
    const run = vi.fn();
    services.commands.addCommand({ id: "t:one", name: "Test one", callback: run });
    services.commands.addCommand({ id: "t:two", name: "Evil <img src=x>", callback: () => undefined });
    const store = new Map<string, string>();
    const kv = { get: async (k: string) => store.get(k) ?? null, set: async (k: string, v: string) => void store.set(k, v) };
    app = mount(CommandPalette, { target: document.body, props: { services, state: kv } });
    await settle();
    uiBus.trigger("openPalette");
    await settle();
    return { services, run, store };
  }
  const input = () => document.querySelector<HTMLInputElement>('[data-testid="palette-input"]')!;
  const key = (k: string) => {
    input().dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
  };

  it("opens on the ui bus with a focused input and lists commands", async () => {
    await open();
    expect(document.querySelector('[role="dialog"][aria-modal="true"]')).not.toBeNull();
    expect(document.activeElement).toBe(input());
    expect(document.querySelectorAll('[data-testid="palette-item"]').length).toBe(2);
  });

  it("typing filters; Enter runs the selection, closes, and records recency", async () => {
    const { run, store } = await open();
    input().value = "one";
    input().dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
    expect(document.querySelectorAll('[data-testid="palette-item"]').length).toBe(1);
    key("Enter");
    await settle();
    await new Promise((r) => setTimeout(r, 5));
    expect(run).toHaveBeenCalledTimes(1);
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    expect(JSON.parse(store.get("ui:recent-commands")!)).toEqual(["t:one"]);
  });

  it("arrows move the selection; Escape closes without running", async () => {
    const { run } = await open();
    key("ArrowDown");
    await settle();
    expect(document.querySelectorAll('[aria-selected="true"]').length).toBe(1);
    expect(document.querySelectorAll('[data-testid="palette-item"]')[1]!.getAttribute("aria-selected")).toBe("true");
    document.querySelector('[role="dialog"]')!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await settle();
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    expect(run).not.toHaveBeenCalled();
  });

  it("renders command names as text, never as HTML", async () => {
    await open();
    expect(document.querySelector("img")).toBeNull();
    expect(document.body.textContent).toContain("<img src=x>");
  });
});

describe("Modal", () => {
  it("traps Tab, closes on Escape and backdrop, and restores focus", async () => {
    const opener = document.createElement("button");
    document.body.append(opener);
    opener.focus();
    const onclose = vi.fn();
    const { createRawSnippet } = await import("svelte");
    const children = createRawSnippet(() => ({ render: () => "<div><button id='m1'>1</button><button id='m2'>2</button></div>" }));
    app = mount(Modal, { target: document.body, props: { label: "T", onclose, children } });
    await settle();
    const dlg = document.querySelector<HTMLElement>('[role="dialog"]')!;
    expect(dlg.getAttribute("aria-modal")).toBe("true");
    expect(document.activeElement!.id).toBe("m1");
    (document.getElementById("m2") as HTMLElement).focus();
    dlg.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true }));
    expect(document.activeElement!.id).toBe("m1");
    dlg.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, bubbles: true, cancelable: true }));
    expect(document.activeElement!.id).toBe("m2");
    dlg.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(onclose).toHaveBeenCalledTimes(1);
    document.querySelector('[data-testid="modal-backdrop"]')!.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    expect(onclose).toHaveBeenCalledTimes(2);
    unmount(app);
    app = undefined;
    expect(document.activeElement).toBe(opener);
  });
});
