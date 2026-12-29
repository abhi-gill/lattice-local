// Settings > Community plugins is REACHABLE in the app shell (05-22 B3): the uiBus "openPlugins"
// event (fired by the `plugins:manage` command) mounts the 05-18 PluginsSettings panel inside a
// modal, showing the curated hash-pinned set with its honest compat badges. ipc/plugins is mocked
// so the panel's Rust-authoritative calls are controlled by the test.
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { mount, unmount, flushSync, tick } from "svelte";
import type { Grants, PluginSummary } from "../../ipc/plugins";

const h = vi.hoisted(() => ({
  listPlugins: vi.fn(),
  installPlugin: vi.fn(),
  activatePlugin: vi.fn(),
  deactivatePlugin: vi.fn(),
  getPluginGrants: vi.fn(),
  setPluginGrants: vi.fn(),
}));
vi.mock("../../ipc/plugins", () => h);

import PluginsModal from "./PluginsModal.svelte";
import { uiBus } from "../../app/ui-bus";

let app: ReturnType<typeof mount> | undefined;

async function settle() {
  for (let i = 0; i < 8; i++) {
    await new Promise((r) => setTimeout(r, 0));
    await tick();
  }
  flushSync();
}
const q = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);

const DFE: PluginSummary = { id: "data-files-editor", name: "Data Files Editor", version: "1.4.0", installed: false, active: false, compat: "works" };
const GIT: PluginSummary = { id: "obsidian-git", name: "Obsidian Git", version: "2.41.1", installed: true, active: true, compat: "partial" };

function seed(plugins: PluginSummary[], grants: Record<string, Grants> = {}) {
  h.listPlugins.mockResolvedValue(plugins.map((p) => ({ ...p })));
  h.getPluginGrants.mockImplementation((id: string) => Promise.resolve(grants[id] ?? { allow: [], deny: [] }));
}

beforeEach(() => {
  document.body.replaceChildren();
  Object.values(h).forEach((f) => f.mockReset());
  seed([DFE, GIT], { "obsidian-git": { allow: ["fs.vault"], deny: [] } });
  app = mount(PluginsModal, { target: document.body });
});
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

describe("Settings > Community plugins reachability (B3)", () => {
  it("stays closed until the openPlugins event fires", async () => {
    await settle();
    expect(q("plugins-modal")).toBeNull();
    expect(q("plugins-settings")).toBeNull();
  });

  it("opens on uiBus 'openPlugins' and renders the curated set", async () => {
    uiBus.trigger("openPlugins");
    await settle();
    expect(q("plugins-modal")).not.toBeNull();
    // The 05-18 panel is mounted inside the shell modal and lists the curated plugins with badges.
    expect(q("plugins-settings")).not.toBeNull();
    const rows = document.querySelectorAll('[data-testid="plugin-row"]');
    expect(rows).toHaveLength(2);
    const compat = [...document.querySelectorAll('[data-testid="plugin-compat"]')].map((c) => c.textContent);
    expect(compat).toEqual(["works", "partial"]);
    // Honest intro copy: a plugin runs inside the app; the curated+pinned set is the real control.
    expect(q("plugins-settings")?.textContent).toContain("curated set of plugins pinned to an exact version and hash");
  });

  it("closes via the footer Close button", async () => {
    uiBus.trigger("openPlugins");
    await settle();
    expect(q("plugins-modal")).not.toBeNull();
    q("plugins-close")!.click();
    await settle();
    expect(q("plugins-modal")).toBeNull();
  });
});
