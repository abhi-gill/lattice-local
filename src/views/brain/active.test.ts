import { beforeAll, beforeEach, describe, expect, it } from "vitest";
import { installMockIpc, emitEvent } from "../../testing/mock-ipc";
import { brainMock, resetBrainMock } from "../../testing/mocks/brain";
import type { BrainSummary } from "../../ipc/brain-types";
import { removeBrain } from "../../ipc/brain";
import { createBrainStore } from "./brain-store";

beforeAll(() => installMockIpc());
beforeEach(() => resetBrainMock());

export const mk = (id: string, name = id, over: Partial<BrainSummary> = {}): BrainSummary => ({
  id,
  name,
  endpoint: "https://x.example/mcp",
  transport: "http",
  auth: "bearer",
  scopes: ["read"],
  enabled: true,
  presetId: null,
  allowPrivateNetwork: false,
  hasCredential: false,
  health: "connected",
  slotOverrides: {},
  ...over,
});

function kv(initial: Record<string, string> = {}) {
  const m = new Map(Object.entries(initial));
  return { m, get: async (k: string) => m.get(k) ?? null, set: async (k: string, v: string) => void m.set(k, v) };
}
const flush = () => new Promise((r) => setTimeout(r, 0));

describe("active brain store (BRAIN-03)", () => {
  it("defaults to the first enabled brain", async () => {
    brainMock.brains = [mk("a", "Alpha", { enabled: false }), mk("b", "Beta")];
    const s = createBrainStore(kv(), "v1");
    await s.load();
    expect(s.activeId).toBe("b");
    s.dispose();
  });

  it("per_vault_active_is_independent", async () => {
    brainMock.brains = [mk("a", "Alpha"), mk("b", "Beta")];
    const store = kv();
    const s1 = createBrainStore(store, "v1");
    const s2 = createBrainStore(store, "v2");
    await s1.load();
    await s2.load();
    s1.setActive("b");
    await flush();
    expect(store.m.get("ui:brain:active:v1")).toBe("b");
    expect(store.m.get("ui:brain:active:v2")).toBe("a");
    const again = createBrainStore(store, "v1");
    await again.load();
    expect(again.activeId).toBe("b");
    for (const s of [s1, s2, again]) s.dispose();
  });

  it("captured_target_survives_switch", async () => {
    brainMock.brains = [mk("a", "Alpha"), mk("b", "Beta")];
    const s = createBrainStore(kv(), "v1");
    await s.load();
    const target = s.captureTarget();
    const ids = s.captureScope();
    s.setActive("b");
    expect(target).toEqual({ brainId: "a", brainName: "Alpha" });
    expect(Object.isFrozen(target)).toBe(true);
    expect(ids).toEqual(["a"]);
    expect(s.captureTarget()?.brainId).toBe("b");
    s.dispose();
  });

  it("scope mode one resolves to exactly the active brain", async () => {
    brainMock.brains = [mk("a"), mk("b")];
    const s = createBrainStore(kv(), "v1");
    await s.load();
    s.setScope("selected", ["a", "b"]);
    expect(s.captureScope()).toEqual(["a", "b"]);
    s.setScope("one");
    s.setActive("b");
    expect(s.captureScope()).toEqual(["b"]);
    s.dispose();
  });

  it("persists and restores scope, dropping unknown ids", async () => {
    brainMock.brains = [mk("a"), mk("b")];
    const store = kv({ "ui:brain:scope:v1": JSON.stringify({ mode: "selected", ids: ["a", "ghost"] }) });
    const s = createBrainStore(store, "v1");
    await s.load();
    expect(s.scope).toEqual({ mode: "selected", ids: ["a"] });
    s.setScope("selected", ["a", "b"]);
    await flush();
    expect(JSON.parse(store.m.get("ui:brain:scope:v1")!)).toEqual({ mode: "selected", ids: ["a", "b"] });
    s.dispose();
  });

  it("stale persisted active id falls back", async () => {
    brainMock.brains = [mk("a")];
    const s = createBrainStore(kv({ "ui:brain:active:v1": "gone" }), "v1");
    await s.load();
    expect(s.activeId).toBe("a");
    s.dispose();
  });

  it("removed_active_falls_back", async () => {
    brainMock.brains = [mk("a", "Alpha"), mk("b", "Beta")];
    const s = createBrainStore(kv(), "v1");
    await s.load();
    s.setActive("a");
    await removeBrain("a", true);
    await s.refresh();
    expect(s.activeId).toBe("b");
    expect(s.captureScope()).toEqual(["b"]);
    s.dispose();
  });

  it("no brains yields no target", async () => {
    const s = createBrainStore(kv(), "v1");
    await s.load();
    expect(s.activeId).toBeNull();
    expect(s.captureTarget()).toBeNull();
    expect(s.captureScope()).toEqual([]);
    s.dispose();
  });

  it("applies brain:health events keyed by brainId", async () => {
    brainMock.brains = [mk("a"), mk("b")];
    const s = createBrainStore(kv(), "v1");
    await s.load();
    await emitEvent("brain:health", { brainId: "b", state: "offline", detail: null, protocol: null });
    await flush();
    expect(s.health).toMatchObject({ a: "connected", b: "offline" });
    s.dispose();
  });

  it("refetches capabilities on brain:capabilities-changed", async () => {
    brainMock.brains = [mk("a")];
    const s = createBrainStore(kv(), "v1");
    await s.load();
    brainMock.capabilities.a = { brainId: "a", tools: [{ name: "t1", description: null, inputSchema: {}, readOnlyHint: null }], resources: [], prompts: [], slots: [] };
    await emitEvent("brain:capabilities-changed", { brainId: "a" });
    await flush();
    await flush();
    expect(s.caps.a?.tools.map((t) => t.name)).toEqual(["t1"]);
    s.dispose();
  });
});
