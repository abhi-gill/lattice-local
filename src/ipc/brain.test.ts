import { beforeEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const invoke = vi.fn();
const listen = vi.fn();
const { FakeChannel } = vi.hoisted(() => ({
  FakeChannel: class {
    onmessage: ((m: unknown) => void) | null = null;
  },
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...a: unknown[]) => invoke(...a), Channel: FakeChannel }));
vi.mock("@tauri-apps/api/event", () => ({ listen: (...a: unknown[]) => listen(...a) }));

import * as ipc from "./index";
import { BRAIN_COMMANDS } from "./brain";

beforeEach(() => {
  invoke.mockReset();
  invoke.mockResolvedValue(undefined);
  listen.mockReset();
});

const cases: Array<[string, () => Promise<unknown>, string, Record<string, unknown> | undefined]> = [
  ["listBrainPresets", () => ipc.listBrainPresets(), "brain_preset_list", undefined],
  ["listBrains", () => ipc.listBrains(), "brain_list", undefined],
  ["addBrain", () => ipc.addBrain({ name: "n" } as ipc.NewBrain), "brain_add", { input: { name: "n" } }],
  ["updateBrain", () => ipc.updateBrain("b", { enabled: false }), "brain_update", { brainId: "b", patch: { enabled: false } }],
  ["removeBrain", () => ipc.removeBrain("b", true), "brain_remove", { brainId: "b", confirmDiscardQueue: true }],
  ["setBrainCredential", () => ipc.setBrainCredential("b", "v"), "brain_set_credential", { brainId: "b", value: "v" }],
  ["clearBrainCredential", () => ipc.clearBrainCredential("b"), "brain_clear_credential", { brainId: "b" }],
  ["connectBrain", () => ipc.connectBrain("b"), "brain_connect", { brainId: "b" }],
  ["disconnectBrain", () => ipc.disconnectBrain("b"), "brain_disconnect", { brainId: "b" }],
  ["testBrainConnection", () => ipc.testBrainConnection("b"), "brain_test_connection", { brainId: "b" }],
  ["getBrainCapabilities", () => ipc.getBrainCapabilities("b"), "brain_capabilities", { brainId: "b" }],
  ["setBrainSlot", () => ipc.setBrainSlot("b", "getPage", "t", true), "brain_slot_set", { brainId: "b", slot: "getPage", tool: "t", confirmed: true }],
  ["cancelBrainSearch", () => ipc.cancelBrainSearch(7), "brain_search_cancel", { searchId: 7 }],
  ["listBrainPages", () => ipc.listBrainPages("b", "c"), "brain_pages_list", { brainId: "b", cursor: "c" }],
  ["listBrainPages(no cursor)", () => ipc.listBrainPages("b"), "brain_pages_list", { brainId: "b", cursor: null }],
  ["getBrainPage", () => ipc.getBrainPage("b", "p"), "brain_page_get", { brainId: "b", pageId: "p" }],
  ["listBrainSkills", () => ipc.listBrainSkills("b"), "brain_skills_list", { brainId: "b" }],
  ["getBrainSkill", () => ipc.getBrainSkill("b", "s"), "brain_skill_get", { brainId: "b", skillId: "s" }],
  ["brainRemember", () => ipc.brainRemember("b", "t", "ti"), "brain_remember", { brainId: "b", text: "t", title: "ti" }],
  ["brainRemember(no title)", () => ipc.brainRemember("b", "t"), "brain_remember", { brainId: "b", text: "t", title: null }],
  ["listBrainQueue", () => ipc.listBrainQueue("b"), "brain_queue_list", { brainId: "b" }],
  ["retryBrainQueueItem", () => ipc.retryBrainQueueItem("b", 3), "brain_queue_retry", { brainId: "b", queueId: 3 }],
  ["discardBrainQueueItem", () => ipc.discardBrainQueueItem("b", 3), "brain_queue_discard", { brainId: "b", queueId: 3 }],
  ["beginBrainOAuth", () => ipc.beginBrainOAuth("b"), "brain_oauth_begin", { brainId: "b" }],
  ["cancelBrainOAuth", () => ipc.cancelBrainOAuth("b"), "brain_oauth_cancel", { brainId: "b" }],
  ["brainRead", () => ipc.brainRead("b", "whoami", { x: 1 }), "brain_read", { brainId: "b", tool: "whoami", args: { x: 1 } }],
  ["brainRead(no args)", () => ipc.brainRead("b", "schema_stats"), "brain_read", { brainId: "b", tool: "schema_stats", args: {} }],
  ["brainPublicInfo", () => ipc.brainPublicInfo("b"), "brain_public_info", { brainId: "b" }],
];

describe("brain wrappers", () => {
  it.each(cases)("%s invokes the exact command with camelCase args", async (_n, call, cmd, args) => {
    await call();
    if (args === undefined) expect(invoke).toHaveBeenCalledWith(cmd);
    else expect(invoke).toHaveBeenCalledWith(cmd, args);
  });

  it.each([
    ["searchBrains", "brain_search", ipc.searchBrains],
    ["recallBrains", "brain_recall", ipc.recallBrains],
  ] as const)("%s passes a Channel and returns the search id", async (_n, cmd, fn) => {
    invoke.mockResolvedValue(42);
    const seen: unknown[] = [];
    const id = await fn(["a", "b"], "q", 10, (e) => seen.push(e));
    expect(id).toBe(42);
    const [name, args] = invoke.mock.calls[0] as [string, Record<string, unknown>];
    expect(name).toBe(cmd);
    expect(args).toMatchObject({ brainIds: ["a", "b"], query: "q", limit: 10 });
    const ch = args.onEvent as InstanceType<typeof FakeChannel>;
    ch.onmessage?.({ kind: "done", id: "x" });
    expect(seen).toEqual([{ kind: "done", id: "x" }]);
  });

  it("event listeners unwrap the payload and return unlisten", async () => {
    const un = vi.fn();
    listen.mockResolvedValue(un);
    const got: unknown[] = [];
    const u = await ipc.onBrainHealth((p) => got.push(p));
    expect(u).toBe(un);
    expect(listen.mock.calls[0][0]).toBe("brain:health");
    (listen.mock.calls[0][1] as (e: { payload: unknown }) => void)({ payload: { brainId: "b" } });
    expect(got).toEqual([{ brainId: "b" }]);
    await ipc.onBrainQueueChanged(() => {});
    await ipc.onBrainCapabilitiesChanged(() => {});
    await ipc.onBrainAuth(() => {});
    expect(listen.mock.calls.map((c) => c[0])).toEqual(["brain:health", "brain:queue-changed", "brain:capabilities-changed", "brain:auth"]);
  });
});

const text = (rel: string): string => new TextDecoder().decode(readFileSync(resolve(__dirname, rel)));

describe("brain command surface", () => {
  const listed = text("../../src-tauri/commands.list")
    .split("\n")
    .map((l: string) => l.trim())
    .filter((l: string) => l.startsWith("brain_"));

  it("BRAIN_COMMANDS equals commands.list brain_* names (27)", () => {
    expect(listed).toHaveLength(27);
    expect([...BRAIN_COMMANDS].sort()).toEqual([...listed].sort());
    expect(new Set(BRAIN_COMMANDS).size).toBe(27);
  });

  it("command strings used in brain.ts equal commands.list", () => {
    const src = text("brain.ts");
    const used = new Set([...src.matchAll(/"(brain_[a-z_]+)"/g)].map((m) => m[1]));
    expect([...used].sort()).toEqual([...listed].sort());
  });

  it("brainRemember takes a single string brain id", () => {
    invoke.mockResolvedValue(undefined);
    // @ts-expect-error an array of brain ids is not accepted: writes target exactly one brain
    void ipc.brainRemember(["a", "b"], "text");
  });

  it("no exported function reads a credential", () => {
    for (const name of Object.keys(ipc)) expect(name).not.toMatch(/token|getCredential|readCredential/i);
  });

  it("parseBrainError reads the [brain/<code>] prefix", () => {
    expect(ipc.parseBrainError("[brain/auth_required] authentication required")).toEqual({ code: "auth_required", message: "authentication required" });
    expect(ipc.parseBrainError(new Error("[brain/offline] brain unreachable")).code).toBe("offline");
    expect(ipc.parseBrainError("boom")).toEqual({ code: "unknown_error", message: "boom" });
    expect(ipc.parseBrainError("[brain/zzz] x").code).toBe("unknown_error");
  });
});
