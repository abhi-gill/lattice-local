// The gaps list's close paths (LCC-28 scope addition): the close button, Escape, a press outside, a press inside (stays
// open), a press on the opener (toggles once), focus returning to the opener, and the document listeners removed on close
// and on destroy. Mocked ipc only; nothing reaches Rust.
import { describe, it, expect, vi, afterEach } from "vitest";
import { mount, unmount, flushSync } from "svelte";
import golden from "../../../fixtures/events/collector-run.jsonl?raw";

const h = vi.hoisted(() => ({ eventsWeek: vi.fn() }));
vi.mock("../../ipc/event-log", () => ({ eventsWeek: h.eventsWeek }));

import EventCoverage from "./EventCoverage.svelte";

let app: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
  h.eventsWeek.mockReset();
});

async function settle() {
  for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 0));
  flushSync();
}

// The same Tuesday as EventCoverage.test.ts: the golden week gives three gaps.
const NOW = new Date("2026-11-04T00:00:00.000Z");
const q = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
const isOpen = () => q("event-gaps-panel") !== null;

async function openList(): Promise<HTMLButtonElement> {
  h.eventsWeek.mockImplementation(async (w: string) => (w === "2026-W45" ? golden : null));
  app = mount(EventCoverage, { target: document.body, props: { now: () => NOW, refreshMs: 1e9 } });
  await settle();
  const opener = q("event-gaps-toggle") as HTMLButtonElement;
  opener.click();
  flushSync();
  return opener;
}

const pressOn = (el: EventTarget) => {
  el.dispatchEvent(new Event("pointerdown", { bubbles: true }));
  flushSync();
};
const escape = () => {
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  flushSync();
};

describe("the recording-gaps list closes", () => {
  it("opens from its opener, and the close button closes it and returns focus to the opener", async () => {
    const opener = await openList();
    expect(isOpen()).toBe(true);
    expect(opener.getAttribute("aria-expanded")).toBe("true");
    const close = q("event-gaps-close") as HTMLButtonElement;
    expect(close.tagName).toBe("BUTTON");
    expect(close.getAttribute("aria-label")).toBe("Close recording gaps");
    close.click();
    flushSync();
    expect(isOpen()).toBe(false);
    expect(opener.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(opener);
  });

  it("Escape closes it and returns focus to the opener", async () => {
    const opener = await openList();
    (q("event-gaps-close") as HTMLButtonElement).focus();
    escape();
    expect(isOpen()).toBe(false);
    expect(document.activeElement).toBe(opener);
  });

  it("a press outside the list closes it", async () => {
    await openList();
    pressOn(document.body);
    expect(isOpen()).toBe(false);
  });

  it("a press inside the list does not close it", async () => {
    await openList();
    pressOn(q("event-gaps-panel")!);
    expect(isOpen()).toBe(true);
    pressOn(q("event-gaps")!.querySelector("li")!);
    expect(isOpen()).toBe(true);
  });

  it("a press on the opener is not outside: the click toggles once, so the list closes and does not reopen", async () => {
    const opener = await openList();
    pressOn(opener); // the press itself must not close the list
    expect(isOpen()).toBe(true);
    opener.click(); // the click toggles it closed
    flushSync();
    expect(isOpen()).toBe(false);
    opener.click(); // and a second click opens it again
    flushSync();
    expect(isOpen()).toBe(true);
  });

  it("Escape with the list closed does nothing", async () => {
    await openList();
    (q("event-gaps-close") as HTMLButtonElement).click();
    flushSync();
    expect(() => escape()).not.toThrow();
    expect(isOpen()).toBe(false);
  });

  it("the document listeners are added while open, and the same ones are removed on close and on destroy", async () => {
    h.eventsWeek.mockImplementation(async (w: string) => (w === "2026-W45" ? golden : null));
    app = mount(EventCoverage, { target: document.body, props: { now: () => NOW, refreshMs: 1e9 } });
    await settle();
    const opener = q("event-gaps-toggle") as HTMLButtonElement;
    const add = vi.spyOn(document, "addEventListener");
    const rem = vi.spyOn(document, "removeEventListener");
    const ours = (spy: typeof add) =>
      spy.mock.calls.filter(([t]) => t === "keydown" || t === "pointerdown").map(([t, fn]) => ({ t, fn }));
    try {
      opener.click(); // open: the effect adds the two document listeners
      flushSync();
      const opened = ours(add);
      expect(opened.map((x) => x.t)).toEqual(["keydown", "pointerdown"]);
      expect(ours(rem)).toEqual([]);

      (q("event-gaps-close") as HTMLButtonElement).click(); // close: the effect's cleanup removes them
      flushSync();
      expect(ours(rem)).toEqual(opened);

      opener.click(); // open again: a fresh pair
      flushSync();
      const reopened = ours(add).slice(opened.length);
      expect(reopened.map((x) => x.t)).toEqual(["keydown", "pointerdown"]);

      unmount(app!); // destroy while open: cleanup removes the pair
      app = undefined;
      expect(ours(rem).slice(opened.length)).toEqual(reopened);
    } finally {
      add.mockRestore();
      rem.mockRestore();
    }
  });
});
