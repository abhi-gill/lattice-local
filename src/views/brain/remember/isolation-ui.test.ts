// T-ISO-13: the UI half of the two-brain isolation gate. Writes go only where the user explicitly chose.
import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { installMockIpc, registerMockCommand } from "../../../testing/mock-ipc";
import { brainMock, brainMockHandlers, resetBrainMock, seedBrains } from "../../../testing/mocks/brain";
import { uiBus } from "../../../app/ui-bus";
import { brainRemember } from "../../../ipc/brain";
import type { RememberReceipt } from "../../../ipc/brain-types";
import type { Services } from "../../../app/services";
import BrainPanel from "../BrainPanel.svelte";
import RememberModal from "./RememberModal.svelte";

beforeAll(() => installMockIpc());
const apps: Array<ReturnType<typeof mount>> = [];
beforeEach(() => resetBrainMock());
afterEach(() => {
  for (const a of apps.splice(0)) unmount(a);
  document.body.replaceChildren();
  registerMockCommand("brain_remember", brainMockHandlers.brain_remember!);
});

const settle = async () => {
  for (let i = 0; i < 8; i++) {
    await new Promise((r) => setTimeout(r, 0));
    await tick();
  }
  flushSync();
};
const q = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
const qa = (id: string) => [...document.querySelectorAll<HTMLElement>(`[data-testid="${id}"]`)];
const kv = (initial: Record<string, string> = {}) => {
  const m = new Map(Object.entries(initial));
  return { get: async (k: string) => m.get(k) ?? null, set: async (k: string, v: string) => void m.set(k, v) };
};

const writable = (name: string) => ({ name, preset: "gbrain", health: "connected" as const });

async function openDialog(withPanel = false, state = kv()) {
  if (withPanel) apps.push(mount(BrainPanel, { target: document.body, props: { services: {} as Services, vaultId: "v", state } }));
  apps.push(mount(RememberModal, { target: document.body }));
  await settle();
  uiBus.trigger("openRemember");
  await settle();
}
async function typeText(text: string) {
  const ta = q("remember-text") as HTMLTextAreaElement;
  ta.value = text;
  ta.dispatchEvent(new Event("input", { bubbles: true }));
  await settle();
}
async function choose(i: number) {
  const radio = qa("remember-radio")[i] as HTMLInputElement;
  radio.checked = true;
  radio.dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
}
const saveBtn = () => q("remember-save") as HTMLButtonElement;
const rememberCalls = () => brainMock.calls.filter((c) => c.name === "brain_remember");

describe("T-ISO-13 UI isolation", () => {
  it("t_iso_13_confirm_label_names_target", async () => {
    seedBrains([writable("Alpha")]);
    await openDialog();
    // A single eligible brain is the only possible target and is named on the button.
    expect(saveBtn().textContent).toBe("Save to Alpha");
    seedBrains([writable("Beta")]);
    uiBus.trigger("openRemember"); // already open: no reload
    await settle();
    expect(saveBtn().textContent).toBe("Save to Alpha");
  });

  it("t_iso_13_two_eligible_no_preselection_and_save_disabled", async () => {
    seedBrains([writable("Alpha"), writable("Beta")]);
    await openDialog();
    const radios = qa("remember-radio") as HTMLInputElement[];
    expect(radios).toHaveLength(2);
    expect(radios.every((r) => !r.checked)).toBe(true);
    expect(saveBtn().textContent).toBe("Choose a brain");
    await typeText("a note");
    expect(saveBtn().disabled).toBe(true);
    await choose(1);
    expect(saveBtn().disabled).toBe(false);
    expect(saveBtn().textContent).toBe("Save to Beta");
    expect(rememberCalls()).toHaveLength(0); // nothing is sent until the click
  });

  it("t_iso_13_ineligible_brains_are_disabled_with_reason", async () => {
    seedBrains([writable("Alpha"), { name: "Reader", preset: "gbrain", health: "connected", scopes: ["read"] }, { name: "Plain", health: "connected", full: true, scopes: ["read", "write"] }]);
    await openDialog();
    const rows = qa("remember-target");
    expect(rows.map((r) => r.getAttribute("data-eligible"))).toEqual(["true", "false", "false"]);
    // Sorted by name: Alpha, Plain, Reader.
    expect(rows[1]!.querySelector('[data-testid="remember-reason"]')!.textContent).toBe("No remember tool mapped");
    expect(rows[2]!.querySelector('[data-testid="remember-reason"]')!.textContent).toBe("Read-only brain");
    expect((qa("remember-radio")[2] as HTMLInputElement).disabled).toBe(true);
  });

  it("t_iso_13_switching_active_brain_in_flight_cannot_change_target", async () => {
    seedBrains([writable("Alpha"), writable("Beta")]);
    const [alpha, beta] = brainMock.brains.map((b) => b.id) as [string, string];
    let release!: (r: RememberReceipt) => void;
    const seen: unknown[] = [];
    registerMockCommand("brain_remember", (a) => {
      seen.push(a.brainId);
      return new Promise<RememberReceipt>((res) => (release = res));
    });
    await openDialog(true);
    await typeText("hello");
    await choose(0); // Alpha
    saveBtn().click();
    await tick();
    // The active brain changes while the request is in flight.
    const sw = q("brain-switcher") as HTMLSelectElement;
    sw.value = beta;
    sw.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    release({ brainId: alpha, brainName: "Alpha", queueId: 1, state: "pending" });
    await settle();
    expect(seen).toEqual([alpha]);
    expect(typeof seen[0]).toBe("string");
    expect(q("remember-receipt")!.textContent).toBe("Queued for Alpha");
  });

  it("t_iso_13_fan_out_rows_carry_brain_badges_and_collapsed_row_lists_origins", async () => {
    seedBrains([writable("Alpha"), writable("Beta")]);
    const state = kv({ "ui:brain:scope:v": JSON.stringify({ mode: "selected", ids: ["mock-1", "mock-2"] }) });
    apps.push(mount(BrainPanel, { target: document.body, props: { services: {} as Services, vaultId: "v", state } }));
    await settle();
    const input = q("brain-search-input") as HTMLInputElement;
    input.value = "cats";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    await tick();
    q("brain-search-submit")!.click();
    await settle();
    const rows = qa("brain-result");
    expect(rows.length).toBeGreaterThan(0);
    for (const r of rows) expect(r.querySelector('[data-testid="brain-badge"]')!.textContent).toMatch(/^(Alpha|Beta)$/);
    const shared = rows.filter((r) => r.textContent?.includes("Shared doc"));
    expect(shared).toHaveLength(1);
    expect(shared[0]!.querySelector('[data-testid="brain-also"]')!.textContent).toMatch(/^also in (Alpha|Beta)$/);
  });

  it("t_iso_13_no_path_passes_an_array_to_remember", async () => {
    seedBrains([writable("Alpha"), writable("Beta")]);
    // Type level: an id list does not compile.
    // @ts-expect-error brainRemember takes one string brain id
    await expect(brainRemember(["mock-1", "mock-2"], "t")).rejects.toMatch(/\[brain\/invalid\]/);
    await openDialog();
    await typeText("note");
    await choose(0);
    saveBtn().click();
    await settle();
    // Runtime: every call made through the dialog carries a plain string id and exactly one command per click.
    const fromDialog = rememberCalls().filter((c) => typeof c.args.brainId === "string");
    expect(fromDialog).toHaveLength(1);
    expect(Array.isArray(fromDialog[0]!.args.brainId)).toBe(false);
    expect(fromDialog[0]!.args.brainId).toBe("mock-1");
    expect(brainMock.queue.filter((x) => x.brainId === "mock-2")).toHaveLength(0);
  });
});
