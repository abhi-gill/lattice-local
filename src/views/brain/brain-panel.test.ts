import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { installMockIpc, emitEvent } from "../../testing/mock-ipc";
import { brainMock, resetBrainMock } from "../../testing/mocks/brain";
import { uiBus } from "../../app/ui-bus";
import type { BrainSummary, Health } from "../../ipc/brain-types";
import type { Services } from "../../app/services";
import BrainPanel from "./BrainPanel.svelte";

beforeAll(() => installMockIpc());
let app: ReturnType<typeof mount> | undefined;
beforeEach(() => resetBrainMock());
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

const settle = async () => {
  for (let i = 0; i < 8; i++) {
    await new Promise((r) => setTimeout(r, 0));
    await tick();
  }
  flushSync();
};

const mk = (id: string, name = id, health: Health = "connected"): BrainSummary => ({
  id,
  name,
  endpoint: "https://x.example/mcp?token=zzz",
  transport: "http",
  auth: "bearer",
  scopes: ["read"],
  enabled: true,
  presetId: null,
  allowPrivateNetwork: false,
  hasCredential: true,
  health,
  slotOverrides: {},
});

function kv(initial: Record<string, string> = {}) {
  const m = new Map(Object.entries(initial));
  return { m, get: async (k: string) => m.get(k) ?? null, set: async (k: string, v: string) => void m.set(k, v) };
}

async function render(store = kv()) {
  app = mount(BrainPanel, { target: document.body, props: { services: {} as Services, vaultId: "v", state: store } });
  await settle();
  return store;
}
const q = (s: string) => document.querySelector<HTMLElement>(s);
const text = () => document.body.textContent ?? "";

describe("BrainPanel", () => {
  it("shows the empty state and Add brain opens connectors", async () => {
    await render();
    expect(text()).toContain("No brains configured");
    const fn = vi.fn();
    uiBus.on("openConnectors", fn);
    q('[data-testid="brain-add"]')!.click();
    expect(fn).toHaveBeenCalledTimes(1);
  });

  it("lists brains, switching persists the choice", async () => {
    brainMock.brains = [mk("a", "Alpha"), mk("b", "Beta")];
    const store = await render();
    const sel = q('[data-testid="brain-switcher"]') as HTMLSelectElement;
    expect([...sel.options].map((o) => o.textContent)).toEqual(["Alpha", "Beta"]);
    sel.value = "b";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(store.m.get("ui:brain:active:v")).toBe("b");
  });

  it.each([
    ["disconnected", "Disconnected"],
    ["connecting", "Connecting"],
    ["connected", "Connected"],
    ["authRequired", "Sign-in required"],
    ["offline", "Offline"],
    ["error", "Error"],
  ] as const)("status chip for %s", async (h, label) => {
    brainMock.brains = [mk("a", "Alpha", h)];
    await render();
    expect(q('[data-testid="brain-status"]')!.textContent?.trim()).toBe(label);
  });

  it("reacts to brain:health events", async () => {
    brainMock.brains = [mk("a")];
    await render();
    await emitEvent("brain:health", { brainId: "a", state: "offline", detail: null, protocol: null });
    await settle();
    expect(q('[data-testid="brain-status"]')!.textContent?.trim()).toBe("Offline");
    expect(q('[data-testid="brain-reconnect"]')).not.toBeNull();
  });

  it("shows missing-slot message and tools, escaping hostile names as text", async () => {
    brainMock.brains = [mk("a")];
    brainMock.capabilities.a = {
      brainId: "a",
      tools: [{ name: "<img src=x onerror=alert(1)>", description: "<b>d</b>", inputSchema: {}, readOnlyHint: null }],
      resources: [],
      prompts: [],
      slots: [{ slot: "search", tool: "x", source: "preset", confirmed: true }],
    };
    await render();
    expect(q('[data-slot="search"]')!.textContent).not.toContain("not exposed");
    expect(q('[data-slot="skills"]')!.textContent).toContain("not exposed by this brain");
    const tool = q('[data-testid="brain-tool"]')!;
    expect(tool.textContent).toBe("<img src=x onerror=alert(1)>");
    expect(document.querySelector("img")).toBeNull();
    expect(document.querySelector("b")).toBeNull();
  });

  it("updates tools on brain:capabilities-changed", async () => {
    brainMock.brains = [mk("a")];
    brainMock.capabilities.a = { brainId: "a", tools: [], resources: [], prompts: [], slots: [] };
    await render();
    expect(text()).toContain("No tools discovered");
    brainMock.capabilities.a = { brainId: "a", tools: [{ name: "fresh", description: null, inputSchema: {}, readOnlyHint: null }], resources: [], prompts: [], slots: [] };
    await emitEvent("brain:capabilities-changed", { brainId: "a" });
    await settle();
    expect(q('[data-testid="brain-tool"]')!.textContent).toBe("fresh");
  });

  it("never renders the endpoint path or query", async () => {
    brainMock.brains = [mk("a")];
    await render();
    expect(q('[data-testid="brain-endpoint"]')!.textContent).toBe("https://x.example");
    expect(text()).not.toContain("zzz");
  });

  it("scope selector toggles selected brains and persists", async () => {
    brainMock.brains = [mk("a", "Alpha"), mk("b", "Beta")];
    const store = await render();
    q('[data-testid="brain-scope-selected"]')!.click();
    await settle();
    const boxes = [...document.querySelectorAll<HTMLInputElement>('[data-testid="brain-scope-brain"]')];
    expect(boxes).toHaveLength(2);
    boxes[1].click();
    await settle();
    expect(JSON.parse(store.m.get("ui:brain:scope:v")!)).toEqual({ mode: "selected", ids: ["a", "b"] });
  });

  it("Reconnect uses the id captured at click time", async () => {
    brainMock.brains = [mk("a", "Alpha", "authRequired"), mk("b", "Beta")];
    await render();
    q('[data-testid="brain-reconnect"]')!.click();
    // Switch away immediately; the call already carries "a".
    const sel = q('[data-testid="brain-switcher"]') as HTMLSelectElement;
    sel.value = "b";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    const calls = brainMock.calls.filter((c) => c.name === "brain_connect");
    expect(calls).toHaveLength(1);
    expect(calls[0].args).toEqual({ brainId: "a" });
  });
});

describe("BrainPanel OAuth sign-in", () => {
  it("panel_shows_sign_in_for_auth_required_oauth", async () => {
    brainMock.brains = [{ ...mk("a", "Alpha", "authRequired"), auth: "oauth", hasCredential: false }, { ...mk("b", "Beta", "authRequired"), hasCredential: false }];
    await render();
    expect(q('[data-testid="brain-signin"]')).not.toBeNull();
    expect(q('[data-testid="brain-reconnect"]')).toBeNull();
    const sw = q('[data-testid="brain-switcher"]') as HTMLSelectElement;
    sw.value = "b";
    sw.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(q('[data-testid="brain-reconnect"]')).not.toBeNull();
    expect(q('[data-testid="brain-signin"]')).toBeNull();
  });

  it("panel_sign_in_invokes_begin", async () => {
    brainMock.brains = [{ ...mk("a", "Alpha", "authRequired"), auth: "oauth", hasCredential: false }];
    brainMock.oauthAutoComplete = false;
    await render();
    q('[data-testid="brain-signin"]')!.click();
    await settle();
    expect(brainMock.calls.find((c) => c.name === "brain_oauth_begin")?.args).toEqual({ brainId: "a" });
    expect(q('[data-testid="brain-auth-phase"]')?.textContent).toBe("Waiting for browser");
    expect(q('[data-testid="brain-cancel-signin"]')).not.toBeNull();
  });

  it("completed sign-in shows Sign out", async () => {
    brainMock.brains = [{ ...mk("a", "Alpha", "authRequired"), auth: "oauth", hasCredential: false }];
    await render();
    q('[data-testid="brain-signin"]')!.click();
    await settle();
    expect(q('[data-testid="brain-signout"]')).not.toBeNull();
    expect(q('[data-testid="brain-auth-phase"]')?.textContent).toBe("Signed in");
  });
});
