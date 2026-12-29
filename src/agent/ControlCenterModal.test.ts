import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import ControlCenterModal from "./ControlCenterModal.svelte";
import { FakeBackend } from "../model/testing-backend";
import { createServices } from "../app/services";
import { uiBus, uiHasListener, type UiEvent } from "../app/ui-bus";
import { clearAgentTabs } from "./tabs";
import { registerAgentViews } from "./registerAgent";
import { getAgentStore } from "./store.svelte";
import type { LintState } from "./okf/lint-source";

let app: ReturnType<typeof mount> | undefined;
const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;

async function setup(files: Record<string, string> = { "a.md": "# a\n" }) {
  const services = createServices(new FakeBackend(files));
  await services.vault.load();
  app = mount(ControlCenterModal, { target: document.body, props: { services } });
  await tick();
  return services;
}
async function open() {
  uiBus.trigger("openAgentCenter");
  await tick();
  await new Promise((r) => setTimeout(r, 50));
  flushSync();
}

beforeEach(() => {
  clearAgentTabs();
  registerAgentViews();
});
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

describe("ControlCenterModal", () => {
  it("is closed until openAgentCenter, then shows Board, Jobs and Lint; Escape closes", async () => {
    await setup();
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    expect(uiHasListener("openAgentCenter" as UiEvent)).toBe(true);
    await open();
    const dlg = document.querySelector('[role="dialog"]');
    expect(dlg?.getAttribute("aria-label")).toBe("Agent control center");
    expect(q("board-view")).not.toBeNull();
    expect(q("jobs-view")).not.toBeNull();
    expect(q("lint-view")).not.toBeNull();
    dlg!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await tick();
    expect(document.querySelector('[role="dialog"]')).toBeNull();
  });

  it("does not run lint before opening, and runs it on open", async () => {
    const services = await setup();
    const store = getAgentStore(services);
    expect(store.get<LintState>("lint")?.data?.result ?? null).toBeNull();
    await open();
    await new Promise((r) => setTimeout(r, 100));
    const st = store.get<LintState>("lint")?.data;
    expect(st?.result !== null || st?.error !== undefined).toBe(true);
  });

  it("renders no write controls (no text inputs or textareas)", async () => {
    await setup();
    await open();
    expect(document.querySelectorAll("textarea, input[type=text]").length).toBe(0);
  });
});
