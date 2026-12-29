import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { installMockIpc } from "../../testing/mock-ipc";
import { brainMock, resetBrainMock, seedBrains } from "../../testing/mocks/brain";
import type { Services } from "../../app/services";
import BrainPanel from "./BrainPanel.svelte";
import PagesTab from "./PagesTab.svelte";
import SkillsTab from "./SkillsTab.svelte";
import SlotMapping from "./settings/SlotMapping.svelte";
import { createBrainStore, type BrainStore } from "./brain-store";
import { getBrainCapabilities, listBrains } from "../../ipc/brain";

beforeAll(() => installMockIpc());
let app: ReturnType<typeof mount> | undefined;
beforeEach(() => {
  resetBrainMock();
  (window as unknown as { __pwned?: number }).__pwned = undefined;
});
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

const settle = async () => {
  for (let i = 0; i < 10; i++) {
    await new Promise((r) => setTimeout(r, 5));
    await tick();
  }
  flushSync();
};
function kv(initial: Record<string, string> = {}) {
  const m = new Map(Object.entries(initial));
  return { m, get: async (k: string) => m.get(k) ?? null, set: async (k: string, v: string) => void m.set(k, v) };
}
const q = (s: string) => document.querySelector<HTMLElement>(s);
const qa = (s: string) => [...document.querySelectorAll<HTMLElement>(s)];
const calls = (name: string) => brainMock.calls.filter((c) => c.name === name);

async function storeFor(): Promise<BrainStore> {
  const store = createBrainStore(kv(), "v");
  await store.load();
  return store;
}

describe("Pages tab", () => {
  beforeEach(() => seedBrains([{ name: "Alpha", health: "connected", full: true }, { name: "Beta", health: "connected", full: true }]));

  it("load_more_appends_pages", async () => {
    const store = await storeFor();
    app = mount(PagesTab, { target: document.body, props: { store } });
    await settle();
    expect(qa('[data-testid="brain-pages-item"]')).toHaveLength(3);
    q('[data-testid="brain-pages-more"]')!.click();
    await settle();
    expect(qa('[data-testid="brain-pages-item"]')).toHaveLength(6);
    expect(q('[data-testid="brain-pages-more"]')).toBeNull();
    expect(calls("brain_pages_list").map((c) => c.args.cursor)).toEqual([null, "c2"]);
  });

  it("hostile_body_is_shown_as_text", async () => {
    const store = await storeFor();
    app = mount(PagesTab, { target: document.body, props: { store } });
    await settle();
    // hostile title is plain text too
    expect(q('[data-testid="brain-pages-item"]')!.textContent).toContain("<b>Page 1</b>");
    expect(document.querySelector("b, img")).toBeNull();
    q('[data-testid="brain-pages-item"] button')!.click();
    await settle();
    const body = q('[data-testid="brain-page-body"]')!;
    expect(body.tagName).toBe("PRE");
    expect(body.textContent).toContain("<script>window.__pwned = 1</script>");
    expect(body.querySelector("script, img")).toBeNull();
    expect((window as unknown as { __pwned?: number }).__pwned).toBeUndefined();
  });

  it("stale_pages_and_truncated_are_marked", async () => {
    brainMock.behavior["mock-1"] = "offline-stale";
    const store = await storeFor();
    app = mount(PagesTab, { target: document.body, props: { store } });
    await settle();
    expect(q('[data-testid="brain-pages-stale"]')!.textContent).toContain("stale");
    qa('[data-testid="brain-pages-item"] button')[2]!.click();
    await settle();
    expect(q('[data-testid="brain-page-stale"]')).not.toBeNull();
    expect(q('[data-testid="brain-page-truncated"]')).not.toBeNull();
  });

  it("page_request_uses_captured_brain", async () => {
    const store = await storeFor();
    app = mount(PagesTab, { target: document.body, props: { store } });
    await settle();
    expect(store.activeId).toBe("mock-1");
    store.setActive("mock-2");
    await settle();
    q('[data-testid="brain-pages-more"]')!.click();
    q('[data-testid="brain-pages-item"] button')!.click();
    await settle();
    expect(calls("brain_pages_list").map((c) => c.args.brainId)).toEqual(["mock-1", "mock-1"]);
    expect(calls("brain_page_get").map((c) => c.args.brainId)).toEqual(["mock-1"]);
    // Refresh re-captures: now the new active brain.
    q('[data-testid="brain-page-back"]')!.click();
    await settle();
    q('[data-testid="brain-pages-refresh"]')!.click();
    await settle();
    expect(calls("brain_pages_list").at(-1)!.args.brainId).toBe("mock-2");
  });

  it("errors_use_fixed_sentences", async () => {
    brainMock.behavior["mock-1"] = "error";
    const store = await storeFor();
    app = mount(PagesTab, { target: document.body, props: { store } });
    await settle();
    expect(q('[data-testid="brain-pages-error"]')!.textContent).toBe("This brain is offline and has nothing cached for this request.");
  });
});

describe("Skills tab", () => {
  beforeEach(() => seedBrains([{ name: "Alpha", health: "connected", full: true }]));

  it("skills_have_no_run_action", async () => {
    const store = await storeFor();
    app = mount(SkillsTab, { target: document.body, props: { store } });
    await settle();
    expect(q('[data-testid="brain-skills-header"]')!.textContent).toBe("Read-only: skills are displayed, never run");
    expect(qa('[data-testid="brain-skill"]')).toHaveLength(2);
    const labels = qa("button, a, [role=button], input[type=submit]").map((b) => b.textContent?.trim());
    expect(labels).toEqual(["Refresh"]);
    expect(labels.join(" ")).not.toMatch(/run|execute|copy|send/i);
  });

  it("expanding_a_skill_shows_its_body_as_text_and_stale_is_marked", async () => {
    brainMock.behavior["mock-1"] = "offline-stale";
    const store = await storeFor();
    app = mount(SkillsTab, { target: document.body, props: { store } });
    await settle();
    expect(qa('[data-testid="brain-skill-stale"]')).toHaveLength(2);
    expect(qa('[data-testid="brain-skill-name"]')[1]!.textContent).toBe("<i>Triage</i>");
    const d = q("details") as HTMLDetailsElement;
    d.open = true;
    d.dispatchEvent(new Event("toggle"));
    await settle();
    const body = q('[data-testid="brain-skill-body"]')!;
    expect(body.textContent).toContain("<script>window.__pwned = 1</script>");
    expect(body.querySelector("script")).toBeNull();
    expect(calls("brain_skill_get").map((c) => c.args.brainId)).toEqual(["mock-1"]);
  });
});

describe("Brain panel tabs", () => {
  async function render() {
    app = mount(BrainPanel, { target: document.body, props: { services: {} as Services, vaultId: "v", state: kv() } });
    await settle();
  }

  it("pages_and_skills_tabs_only_when_exposed", async () => {
    seedBrains([{ name: "Alpha", health: "connected", full: true }, { name: "Zed", preset: "gbrain", health: "connected" }]);
    await render();
    expect(qa('[data-testid^="brain-subtab-"]').map((t) => t.dataset.testid)).toEqual(["brain-subtab-search", "brain-subtab-pages", "brain-subtab-skills", "brain-subtab-queue"]);
    q('[data-testid="brain-subtab-pages"]')!.click();
    await settle();
    expect(q('[data-testid="brain-pages-tab"]')).not.toBeNull();
    const sw = q('[data-testid="brain-switcher"]') as HTMLSelectElement;
    sw.value = "mock-2";
    sw.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(q('[data-testid="brain-subtab-pages"]')).toBeNull();
    expect(q('[data-testid="brain-subtab-skills"]')).toBeNull();
    expect(q('[data-testid="brain-slots"] [data-slot="skills"]')!.textContent).toContain("not exposed by this brain");
  });
});

describe("SlotMapping", () => {
  beforeEach(() => seedBrains([{ name: "Alpha", health: "connected", full: true }, { name: "Beta", health: "connected" }]));

  async function render(index = 0) {
    const brain = (await listBrains())[index]!;
    app = mount(SlotMapping, { target: document.body, props: { brain } });
    await settle();
  }
  const row = (slot: string) => q(`[data-testid="slot-row"][data-slot="${slot}"]`)!;
  const choose = async (slot: string, value: string) => {
    const sel = row(slot).querySelector("select")!;
    sel.value = value;
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
  };

  it("suggested_read_slot_can_be_confirmed", async () => {
    await render();
    expect(row("listPages").querySelector('[data-testid="slot-source"]')!.textContent).toBe("Suggested");
    row("listPages").querySelector<HTMLElement>('[data-testid="slot-confirm"]')!.click();
    await settle();
    const set = calls("brain_slot_set");
    expect(set).toHaveLength(1);
    expect(set[0]!.args).toMatchObject({ slot: "listPages", tool: "list_pages", confirmed: false });
    expect(row("listPages").querySelector('[data-testid="slot-source"]')!.textContent).toBe("You chose");
    expect(row("listPages").querySelector('[data-testid="slot-confirm"]')).toBeNull();
  });

  it("remember_has_no_confirm_button_and_needs_explicit_confirmation_checkbox", async () => {
    await render();
    expect(row("remember").querySelector('[data-testid="slot-confirm"]')).toBeNull();
    expect(row("remember").querySelector('[data-testid="slot-source"]')!.textContent).toBe("Not exposed");
    await choose("remember", "save_note");
    expect(calls("brain_slot_set")).toHaveLength(0);
    const panel = q('[data-testid="slot-remember-confirm"]')!;
    expect(panel.textContent).toContain("save_note");
    expect(q('[data-testid="slot-remember-schema"]')!.textContent).toContain('"text"');
    expect(q('[data-testid="slot-remember-schema"]')!.querySelector("img")).toBeNull();
    expect(panel.textContent).toContain("I confirm this tool saves data to Alpha");
    const save = q('[data-testid="slot-remember-save"]') as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    save.click();
    await settle();
    expect(calls("brain_slot_set")).toHaveLength(0);
    const ack = q('[data-testid="slot-remember-ack"]') as HTMLInputElement;
    ack.checked = true;
    ack.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(save.disabled).toBe(false);
    save.click();
    await settle();
    expect(calls("brain_slot_set")[0]!.args).toMatchObject({ slot: "remember", tool: "save_note", confirmed: true });
    expect(row("remember").querySelector('[data-testid="slot-source"]')!.textContent).toBe("You chose");
    expect(q('[data-testid="slot-remember-confirm"]')).toBeNull();
  });

  it("cancelling_the_remember_confirmation_sends_nothing", async () => {
    await render();
    await choose("remember", "save_note");
    q('[data-testid="slot-remember-cancel"]')!.click();
    await settle();
    expect(calls("brain_slot_set")).toHaveLength(0);
    expect(q('[data-testid="slot-remember-confirm"]')).toBeNull();
  });

  it("tool_options_come_from_this_brains_profile", async () => {
    await render();
    const options = [...row("search").querySelectorAll("option")].map((o) => o.value);
    const profile = await getBrainCapabilities("mock-1");
    expect(options).toEqual(["", ...profile.tools.map((t) => t.name)]);
    expect(options).toContain("save_note");
    // The other brain's profile only has "search": its options must not include Alpha's tools.
    unmount(app!);
    document.body.replaceChildren();
    await render(1);
    expect([...row("search").querySelectorAll("option")].map((o) => o.value)).toEqual(["", "search"]);
  });

  it("override_read_slot_passes_confirmed_false_and_none_clears", async () => {
    await render();
    await choose("search", "get_page");
    expect(calls("brain_slot_set")[0]!.args).toMatchObject({ slot: "search", tool: "get_page", confirmed: false });
    await choose("search", "");
    expect(calls("brain_slot_set")[1]!.args).toMatchObject({ slot: "search", tool: null, confirmed: false });
  });
});
