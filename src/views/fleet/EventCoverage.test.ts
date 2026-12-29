// The fleet view's event-log coverage line (LCC-19): reads the owner week's files through the mocked ipc and shows the
// share recorded and the gaps. Nothing here reaches Rust.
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

// Tuesday 2026-11-03 18:00 Chicago (CST): the owner week began Monday 2026-11-02 06:00Z.
const NOW = new Date("2026-11-04T00:00:00.000Z");

describe("EventCoverage", () => {
  it("asks only for the UTC weeks the week so far touches, and shows the share and the gaps", async () => {
    h.eventsWeek.mockImplementation(async (w: string) => (w === "2026-W45" ? golden : null));
    app = mount(EventCoverage, { target: document.body, props: { now: () => NOW, refreshMs: 1e9 } });
    await settle();
    expect(h.eventsWeek.mock.calls.map((c) => c[0])).toEqual(["2026-W45"]); // the window ends now, still in W45
    // Window: Mon 06:00Z to Wed 00:00Z = 42 h; observed 12.5 h of the golden day => 29 %.
    expect(document.querySelector('[data-testid="event-coverage"]')?.textContent?.trim()).toBe("recorded 29% of this week");
    const toggle = document.querySelector<HTMLButtonElement>('[data-testid="event-gaps-toggle"]')!;
    expect(toggle.textContent?.trim()).toBe("3 gaps");
    toggle.click();
    flushSync();
    const items = [...document.querySelectorAll('[data-testid="event-gaps"] li')].map((li) => li.textContent);
    expect(items).toHaveLength(3);
    expect(items[1]).toContain("the bridge could not read the fleets");
    expect(items[2]).toContain("Lattice was not recording");
  });

  it("says when the log cannot be read, and shows nothing secret or path-like", async () => {
    h.eventsWeek.mockRejectedValue(new Error("/Users/someone/Library/x: permission denied"));
    app = mount(EventCoverage, { target: document.body, props: { now: () => NOW, refreshMs: 1e9 } });
    await settle();
    const text = document.body.textContent ?? "";
    expect(text).toContain("event log unavailable");
    expect(text).not.toContain("/Users");
  });

  it("an empty week reads as 0 % with one gap", async () => {
    h.eventsWeek.mockResolvedValue(null);
    app = mount(EventCoverage, { target: document.body, props: { now: () => NOW, refreshMs: 1e9 } });
    await settle();
    expect(document.querySelector('[data-testid="event-coverage"]')?.textContent?.trim()).toBe("recorded 0% of this week");
    expect(document.querySelector('[data-testid="event-gaps-toggle"]')?.textContent?.trim()).toBe("1 gap");
  });
});
