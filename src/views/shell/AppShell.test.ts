import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";

// The control centers are heavy (IPC, polling); the shell's own job is the tab switch, so stub them.
vi.mock("../fleet/FleetBoard.svelte", async () => ({ default: (await import("./testing/Stub.svelte")).default }));
vi.mock("../inbox/InboxView.svelte", async () => ({ default: (await import("./testing/Stub.svelte")).default }));
vi.mock("../brains/BrainsView.svelte", async () => ({ default: (await import("./testing/Stub.svelte")).default }));
const h = vi.hoisted(() => ({
  appInfo: vi.fn<() => Promise<{ name: string; version: string; identifier?: string }>>(),
}));
vi.mock("../../ipc/app", () => ({ appInfo: h.appInfo }));

import AppShell from "./AppShell.svelte";

let app: ReturnType<typeof mount> | undefined;
const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;
const body = (n: number) => document.querySelectorAll(".shell-body")[n] as HTMLElement;

async function render() {
  app = mount(AppShell, { target: document.body });
  await tick();
  flushSync();
}
beforeEach(() => {
  localStorage.clear();
  h.appInfo.mockReset().mockResolvedValue({ name: "Lattice", version: "0.0.0" });
});
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

describe("AppShell tabs", () => {
  it("has Fleets, Inbox, and Brains tabs; Fleets is the default", async () => {
    await render();
    expect([...document.querySelectorAll(".shell-tabs button")].map((b) => b.textContent?.trim())).toEqual(["Fleets", "Inbox", "Brains"]);
    expect(body(0).hidden).toBe(false);
    expect(body(1).hidden).toBe(true);
    expect(body(2).hidden).toBe(true);
  });

  it("switches between Fleets, Inbox, and Brains, keeps every view mounted, and remembers the tab", async () => {
    await render();
    q("nav-inbox")!.click();
    flushSync();
    expect(body(1).hidden).toBe(false);
    expect(body(0).hidden).toBe(true);
    expect(q("nav-inbox")!.getAttribute("aria-current")).toBe("page");
    expect(localStorage.getItem("lattice:tab")).toBe("inbox");

    q("nav-brains")!.click();
    flushSync();
    expect(body(2).hidden).toBe(false);
    expect(body(0).hidden).toBe(true);
    expect(q("nav-brains")!.getAttribute("aria-current")).toBe("page");
    expect(localStorage.getItem("lattice:tab")).toBe("brains");
    expect(document.querySelectorAll("[data-testid^=stub-]")).toHaveLength(3);
  });

  it("restores the saved inbox or brains tab and falls back on unknown values", async () => {
    localStorage.setItem("lattice:tab", "inbox");
    await render();
    expect(body(1).hidden).toBe(false);
    unmount(app!);
    document.body.replaceChildren();
    localStorage.setItem("lattice:tab", "brains");
    await render();
    expect(body(2).hidden).toBe(false);
    unmount(app!);
    document.body.replaceChildren();
    localStorage.setItem("lattice:tab", "bogus");
    await render();
    expect(body(0).hidden).toBe(false);
  });
});
