import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { installMockIpc, emitEvent } from "../../testing/mock-ipc";
import { brainMock, resetBrainMock, seedBrains } from "../../testing/mocks/brain";
import { createBrainStore } from "./brain-store";
import QueueTab from "./QueueTab.svelte";

beforeAll(() => installMockIpc());
let app: ReturnType<typeof mount> | undefined;
let kvData: Record<string, string> = {};
const kv = { get: async (k: string) => kvData[k] ?? null, set: async (k: string, v: string) => void (kvData[k] = v) };
beforeEach(() => {
  resetBrainMock();
  kvData = {};
});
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
const all = (id: string) => [...document.querySelectorAll<HTMLElement>(`[data-testid="${id}"]`)];
const q = (id: string) => all(id)[0] ?? null;

async function open(seeds: Parameters<typeof seedBrains>[0]) {
  seedBrains(seeds);
  const store = createBrainStore(kv, "v");
  await store.load();
  app = mount(QueueTab, { target: document.body, props: { store } });
  await settle();
  return store;
}

describe("QueueTab", () => {
  it("lists items of the active brain with states", async () => {
    await open([
      { name: "A", preset: "gbrain", health: "connected", queue: [{ state: "pending", preview: "<b>one</b>" }, { state: "uncertain", preview: "two" }] },
      { name: "B", preset: "gbrain", health: "connected", queue: [{ state: "pending", preview: "other brain" }] },
    ]);
    expect(all("brain-queue-item")).toHaveLength(2);
    expect(q("brain-queue-preview")?.textContent).toBe("<b>one</b>");
    expect(q("brain-queue-list")?.querySelector("b")).toBeNull();
    expect(document.body.textContent).not.toContain("other brain");
  });

  it("uncertain_without_key_help_text", async () => {
    await open([{ name: "A", preset: "gbrain", health: "connected", queue: [{ state: "uncertain", preview: "x" }] }]);
    expect(q("brain-queue-help")?.textContent).toBe("May already be saved. Retry sends it again; Discard drops it.");
  });

  it("retry_uses_loaded_brain_id", async () => {
    const store = await open([
      { name: "A", preset: "gbrain", health: "connected", queue: [{ state: "uncertain", preview: "x" }] },
      { name: "B", preset: "gbrain", health: "connected" },
    ]);
    const a = brainMock.brains[0]!.id;
    const b = brainMock.brains[1]!.id;
    expect(store.activeId).toBe(a);
    // Switch active but do not let the reload finish before the click: the row still carries A's id.
    const retryBtn = q("brain-queue-retry")!;
    store.setActive(b);
    retryBtn.click();
    await settle();
    const call = brainMock.calls.find((c) => c.name === "brain_queue_retry")!;
    expect(call.args.brainId).toBe(a);
  });

  it("discard asks for confirmation then uses the loaded brain", async () => {
    await open([{ name: "A", preset: "gbrain", health: "connected", queue: [{ state: "pending", preview: "x" }] }]);
    q("brain-queue-discard")!.click();
    await settle();
    expect(brainMock.calls.some((c) => c.name === "brain_queue_discard")).toBe(false);
    q("brain-queue-discard-yes")!.click();
    await settle();
    expect(brainMock.calls.find((c) => c.name === "brain_queue_discard")?.args.brainId).toBe(brainMock.brains[0]!.id);
    expect(all("brain-queue-item")).toHaveLength(0);
  });

  it("events_for_other_brains_ignored, matching events refresh", async () => {
    await open([
      { name: "A", preset: "gbrain", health: "connected" },
      { name: "B", preset: "gbrain", health: "connected" },
    ]);
    const [a, b] = brainMock.brains.map((x) => x.id) as [string, string];
    const listCalls = () => brainMock.calls.filter((c) => c.name === "brain_queue_list").length;
    const before = listCalls();
    await emitEvent("brain:queue-changed", { brainId: b });
    await settle();
    expect(listCalls()).toBe(before);
    brainMock.queue.push({ id: 99, brainId: a, clientRequestId: "r", tool: "remember", state: "pending", attempts: 0, lastError: null, createdAt: 1, preview: "fresh" });
    await emitEvent("brain:queue-changed", { brainId: a });
    await settle();
    expect(listCalls()).toBe(before + 1);
    expect(q("brain-queue-preview")?.textContent).toBe("fresh");
  });
});
