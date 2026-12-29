import { beforeAll, beforeEach, describe, expect, it } from "vitest";
import { installMockIpc } from "../mock-ipc";
import { BRAIN_COMMANDS, addBrain, brainPublicInfo, brainRead, clearBrainCredential, connectBrain, disconnectBrain, getBrainCapabilities, listBrains, beginBrainOAuth, setBrainCredential, setBrainSlot } from "../../ipc";
import type { NewBrain } from "../../ipc/brain-types";
import { brainMock, brainMockHandlers, resetBrainMock, seedBrains } from "./brain";

beforeAll(() => installMockIpc());
beforeEach(() => resetBrainMock());

const spec: NewBrain = {
  name: "B",
  endpoint: "https://x.example/mcp",
  transport: "http",
  auth: "bearer",
  scopes: ["read"],
  oauthScopes: [],
  presetId: null,
  allowPrivateNetwork: false,
  stdio: null,
};

describe("brain mock", () => {
  it("registers a handler for every one of the 27 commands", () => {
    expect(BRAIN_COMMANDS).toHaveLength(27);
    expect(Object.keys(brainMockHandlers).sort()).toEqual([...BRAIN_COMMANDS].sort());
  });

  it("brain_read mirrors the Rust allowlist, argument checks and offered-tool check", async () => {
    seedBrains([{ name: "R", health: "connected", tools: ["whoami", "put_page"] }]);
    const id = brainMock.brains[0].id;
    const r = await brainRead(id, "whoami");
    expect(r).toMatchObject({ tool: "whoami", isError: false, truncated: false, stale: false });
    await expect(brainRead(id, "put_page")).rejects.toMatch(/^\[brain\/invalid\]/);
    await expect(brainRead(id, "get_tags")).rejects.toMatch(/not offered/);
    await expect(brainRead(id, "whoami", { a: { b: { c: { d: {} } } } })).rejects.toMatch(/too deep/);
    await expect(brainRead(id, "whoami", { k: "x".repeat(5000) })).rejects.toMatch(/too large/);
  });

  it("brain_public_info reports health and never needs a credential", async () => {
    seedBrains([{ name: "P", hasCredential: false }]);
    const info = await brainPublicInfo(brainMock.brains[0].id);
    expect(info.health?.status).toBe("ok");
    expect(info.error).toBeNull();
    await expect(brainPublicInfo("nope")).rejects.toBe("[brain/unknown] unknown brain");
  });

  it("oauth begin on an unknown brain rejects loudly", async () => {
    await expect(beginBrainOAuth("x")).rejects.toBe("[brain/unknown] unknown brain");
  });

  it("drops credential values: only presence is stored, calls are redacted", async () => {
    const b = await addBrain({ ...spec, scopes: ["read"], oauthScopes: [] });
    await setBrainCredential(b.id, "s3cret-value");
    expect(brainMock.hasCredential[b.id]).toBe(true);
    const json = JSON.stringify(brainMock);
    expect(json).not.toContain("s3cret-value");
    expect(brainMock.calls.find((c) => c.name === "brain_set_credential")?.args).toEqual({ brainId: b.id, value: "<dropped>" });
    expect((await listBrains())[0].hasCredential).toBe(true);
  });

  it("brain_add validates the name and applies the preset", async () => {
    await expect(addBrain({ ...spec, name: "  " })).rejects.toBe("[brain/invalid] name is required");
    const b = await addBrain({ ...spec, presetId: "gbrain" });
    expect(b.id).toMatch(/^mock-\d+$/);
    expect(b.slotOverrides.search).toBe("search");
  });

  it("connect without a credential is authRequired, with one is connected, and emits health", async () => {
    const b = await addBrain(spec);
    expect((await connectBrain(b.id)).state).toBe("authRequired");
    await setBrainCredential(b.id, "x");
    expect((await connectBrain(b.id)).state).toBe("connected");
    expect((await disconnectBrain(b.id)) ?? null).toBeNull();
    expect((await listBrains())[0].health).toBe("disconnected");
  });

  it("capabilities are gbrain-shaped for preset brains and generic otherwise", async () => {
    const g = await addBrain({ ...spec, presetId: "gbrain" });
    const o = await addBrain(spec);
    await setBrainCredential(g.id, "x");
    await setBrainCredential(o.id, "x");
    await connectBrain(g.id);
    await connectBrain(o.id);
    const gc = await getBrainCapabilities(g.id);
    expect(gc.tools.map((t) => t.name)).toContain("get_page");
    expect(gc.slots.find((s) => s.slot === "skills")?.source).toBe("none");
    expect((await getBrainCapabilities(o.id)).tools.map((t) => t.name)).toEqual(["search"]);
  });

  it("slot_set stores the override; clear credential flips only the flag", async () => {
    const b = await addBrain(spec);
    await setBrainCredential(b.id, "x");
    await connectBrain(b.id);
    const cap = await setBrainSlot(b.id, "search", "query", true);
    expect(cap.slots.find((s) => s.slot === "search")).toMatchObject({ tool: "query", source: "override" });
    await clearBrainCredential(b.id);
    expect((await listBrains())[0].hasCredential).toBe(false);
  });
});
