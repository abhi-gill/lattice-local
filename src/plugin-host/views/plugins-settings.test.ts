// Settings > Plugins panel + honest grant-consent flow (PLGN-06, D-01/D-06/D-08).
//
// The ipc/plugins module is mocked so the test controls Rust's authoritative answers. The whole
// point: the webview UI can never show a grant enabled that Rust did not persist (T-05-18-1), and
// the consent copy is honest about the in-realm trust model (T-05-18-2).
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

import PluginsSettings from "./PluginsSettings.svelte";
import GrantConsent from "./GrantConsent.svelte";

let app: ReturnType<typeof mount> | undefined;

async function settle() {
  for (let i = 0; i < 8; i++) {
    await new Promise((r) => setTimeout(r, 0));
    await tick();
  }
  flushSync();
}
const q = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
const cb = (id: string) => q(id) as HTMLInputElement;
const click = async (id: string) => {
  q(id)!.click();
  await settle();
};
const toggle = async (id: string, on: boolean) => {
  const el = cb(id);
  el.checked = on;
  el.dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
};

const DFE: PluginSummary = { id: "data-files-editor", name: "Data Files Editor", version: "1.4.0", installed: false, active: false, compat: "works" };
const GIT: PluginSummary = { id: "obsidian-git", name: "Obsidian Git", version: "2.41.1", installed: true, active: true, compat: "partial" };

function seed(plugins: PluginSummary[], grants: Record<string, Grants> = {}) {
  h.listPlugins.mockResolvedValue(plugins.map((p) => ({ ...p })));
  h.getPluginGrants.mockImplementation((id: string) => Promise.resolve(grants[id] ?? { allow: [], deny: [] }));
}

async function mountPanel() {
  app = mount(PluginsSettings, { target: document.body });
  await settle();
}

beforeEach(() => {
  document.body.replaceChildren();
  Object.values(h).forEach((f) => f.mockReset());
  h.installPlugin.mockImplementation((id: string) => Promise.resolve({ ...DFE, id, installed: true }));
  h.activatePlugin.mockResolvedValue({ token: "t", grants: { allow: [], deny: [] }, basePath: "/p" });
  h.deactivatePlugin.mockResolvedValue(undefined);
});
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

describe("PluginsSettings panel", () => {
  it("lists the curated set with version, compat badge and the pinned hash", async () => {
    seed([DFE, GIT]);
    await mountPanel();
    const rows = document.querySelectorAll('[data-testid="plugin-row"]');
    expect(rows).toHaveLength(2);
    expect(q("plugin-name")?.textContent).toContain("Data Files Editor");
    const compat = document.querySelectorAll('[data-testid="plugin-compat"]');
    expect([...compat].map((c) => c.textContent)).toEqual(["works", "partial"]);
    // The pinned sha256 is surfaced from the curated manifest (D-12).
    const hashes = [...document.querySelectorAll('[data-testid="plugin-hash"]')].map((e) => e.getAttribute("title"));
    expect(hashes).toContain("e30cf8dfb7a667ecbddce6e91e9da1d088b2f1b92b79920b74d25e7153acaca4");
    // Partial plugins surface their honest reason; a "works" plugin shows no caveat note.
    const notes = [...document.querySelectorAll('[data-testid="plugin-note"]')];
    expect(notes).toHaveLength(1);
    expect(notes[0]!.textContent).toContain("askpass");
  });

  it("install / activate / deactivate drive the ipc commands", async () => {
    seed([DFE, GIT]);
    await mountPanel();
    expect(q("plugin-install")).not.toBeNull(); // DFE not installed
    await click("plugin-install");
    expect(h.installPlugin).toHaveBeenCalledWith("data-files-editor");
    await click("plugin-deactivate"); // GIT is active
    expect(h.deactivatePlugin).toHaveBeenCalledWith("obsidian-git");
  });

  it("refused_grant_not_shown_enabled: a widening Rust does not persist never appears enabled", async () => {
    seed([GIT], { "obsidian-git": { allow: ["fs.vault"], deny: [] } });
    // Rust declines the native confirmation and returns the UNCHANGED table.
    h.setPluginGrants.mockResolvedValue({ allow: ["fs.vault"], deny: [] });
    await mountPanel();
    await toggle("plugin-grant-obsidian-git-exec.git", true);
    // Widening opens the honest consent; the user requests it.
    expect(q("grant-consent")).not.toBeNull();
    await click("grant-consent-request");
    // Rust refused -> the UI reflects Rust state only: the toggle is NOT enabled, and the grant is not listed.
    expect(cb("plugin-grant-obsidian-git-exec.git").checked).toBe(false);
    expect(q("plugin-granted")?.textContent).not.toContain("Run git");
    // The webview can never self-elevate: it always asks Rust with confirmed=false.
    expect(h.setPluginGrants).toHaveBeenCalledWith("obsidian-git", { allow: ["fs.vault", "exec.git"], deny: [] }, false);
  });

  it("a widening Rust persists becomes enabled and is listed as granted", async () => {
    seed([GIT], { "obsidian-git": { allow: ["fs.vault"], deny: [] } });
    h.setPluginGrants.mockResolvedValue({ allow: ["fs.vault", "exec.git"], deny: [] });
    await mountPanel();
    await toggle("plugin-grant-obsidian-git-exec.git", true);
    await click("grant-consent-request");
    expect(cb("plugin-grant-obsidian-git-exec.git").checked).toBe(true);
    expect(q("plugin-granted")?.textContent).toContain("Run git");
  });

  it("revoking a grant narrows immediately with no consent prompt (confirmed=false)", async () => {
    seed([GIT], { "obsidian-git": { allow: ["fs.vault", "exec.git"], deny: [] } });
    h.setPluginGrants.mockResolvedValue({ allow: ["fs.vault"], deny: [] });
    await mountPanel();
    await toggle("plugin-grant-obsidian-git-exec.git", false);
    expect(q("grant-consent")).toBeNull(); // narrowing needs no native confirmation
    expect(h.setPluginGrants).toHaveBeenCalledWith("obsidian-git", { allow: ["fs.vault"], deny: [] }, false);
    expect(cb("plugin-grant-obsidian-git-exec.git").checked).toBe(false);
  });
});

describe("GrantConsent honest copy (D-01, D-08)", () => {
  it("consent_copy_is_honest: states the in-realm model and the exec.git arbitrary-code disclosure", async () => {
    app = mount(GrantConsent, {
      target: document.body,
      props: { plugin: GIT, resources: ["exec.git"] as const, onrequest: () => {}, oncancel: () => {} },
    });
    await settle();
    const honest = q("grant-consent-honest")!.textContent!;
    expect(honest).toContain("runs inside the app");
    expect(honest).toContain("grants limit what it is expected to do, not what hostile code could do");
    // The curated, hash-pinned set is named as the real protection (D-01).
    expect(q("grant-consent-curated")?.textContent).toContain("curated");
    // exec.git is disclosed as able to run arbitrary code via repo-local git config/hooks (D-08).
    const execGit = q("grant-consent-execgit")!.textContent!;
    expect(execGit).toContain("arbitrary code");
    expect(execGit.toLowerCase()).toContain(".git/config");
  });

  it("omits the exec.git disclosure when git is not among the requested resources", async () => {
    app = mount(GrantConsent, {
      target: document.body,
      props: { plugin: DFE, resources: ["fs.vault"] as const, onrequest: () => {}, oncancel: () => {} },
    });
    await settle();
    expect(q("grant-consent-execgit")).toBeNull();
    expect(q("grant-consent-honest")?.textContent).toContain("hostile code could do");
  });
});
