import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { mount, unmount, flushSync, tick } from "svelte";
import type { LocalHerdConfigInfo } from "../../ipc/fleet";
import type { BrainSummary } from "../../ipc/brain-types";

const h = vi.hoisted(() => ({
  localHerdConfigGet: vi.fn(),
  localHerdConfigSet: vi.fn(),
  localHerdConfigSync: vi.fn(),
  localHerdCreate: vi.fn(),
  listBrains: vi.fn(),
}));

vi.mock("../../ipc/fleet", async (orig) => ({
  ...(await orig<typeof import("../../ipc/fleet")>()),
  localHerdConfigGet: h.localHerdConfigGet,
  localHerdConfigSet: h.localHerdConfigSet,
  localHerdConfigSync: h.localHerdConfigSync,
  localHerdCreate: h.localHerdCreate,
}));

vi.mock("../../ipc/brain", async (orig) => ({
  ...(await orig<typeof import("../../ipc/brain")>()),
  listBrains: h.listBrains,
}));

import LocalHerdCreate from "./LocalHerdCreate.svelte";

const CONFIG: LocalHerdConfigInfo = {
  repoSlug: "org/herd-fleet",
  repoUrl: "git@github.com:org/herd-fleet.git",
  repoDir: "/Users/test/Github/herd-fleet",
  cloned: true,
  branch: "main",
  headShort: "d819b10",
  dirty: false,
  roles: [
    { name: "Orchestrator", model: "opus", effort: "high", fast: true, prompt: "roles/orchestrator.md" },
    { name: "Lead-Dev", model: "opus", effort: "high", fast: false, prompt: "roles/lead-dev.md" },
    { name: "Junior-Dev-1", model: "sonnet", effort: "medium", fast: false, prompt: "roles/junior-dev.md" },
  ],
  defaultOperator: "Jane Doe",
  defaultBrainName: "local-brain",
  defaultBrainUrl: "http://127.0.0.1:8080/mcp",
  existingHerds: ["main"],
  herdrInstalled: true,
  claudeInstalled: true,
};

const BRAINS: BrainSummary[] = [
  {
    id: "local-1",
    name: "Local Dev Brain",
    endpoint: "http://127.0.0.1:8080/mcp",
    transport: "http",
    auth: "none",
    scopes: ["read", "write"],
    enabled: true,
    presetId: null,
    allowPrivateNetwork: true,
    hasCredential: false,
    health: "connected",
    slotOverrides: {},
  },
  {
    id: "remote-1",
    name: "Team Brain",
    endpoint: "https://team-brain.example.com/mcp",
    transport: "http",
    auth: "bearer",
    scopes: ["read", "write"],
    enabled: true,
    presetId: null,
    allowPrivateNetwork: false,
    hasCredential: true,
    health: "connected",
    slotOverrides: {},
  },
];

let app: ReturnType<typeof mount> | undefined;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    await tick();
  }
  flushSync();
}

beforeEach(() => {
  h.localHerdConfigGet.mockReset().mockResolvedValue(structuredClone(CONFIG));
  h.localHerdConfigSet.mockReset().mockImplementation(async (input) => ({
    ...structuredClone(CONFIG),
    repoUrl: input.repoUrl ?? CONFIG.repoUrl,
    repoDir: input.repoDir ?? CONFIG.repoDir,
    repoSlug: "custom/fleet",
  }));
  h.localHerdConfigSync.mockReset().mockResolvedValue({
    config: structuredClone(CONFIG),
    action: "pulled",
    note: "Already up to date.",
  });
  h.localHerdCreate.mockReset().mockResolvedValue({
    name: "review",
    session: "Herd-review",
    homeDir: "/Users/test/herd-review",
    envPath: "/Users/test/.config/herd/herds/review.env",
    syncNote: "up to date",
    startedServer: true,
    startedTeam: false,
    warnings: [],
    output: "ok",
  });
  h.listBrains.mockReset().mockResolvedValue(structuredClone(BRAINS));
});

afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

function setInput(testId: string, value: string): void {
  const el = document.querySelector<HTMLInputElement>(`[data-testid="${testId}"]`)!;
  el.value = value;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  flushSync();
}

describe("LocalHerdCreate", () => {
  it("loads fleet config, pre-fills operator & roles, and validates duplicate/bad herd names", async () => {
    app = mount(LocalHerdCreate, { target: document.body, props: {} });
    await settle();

    expect(document.querySelector('[data-testid="lhc-repo-bar"]')?.textContent).toContain("main@d819b10");
    expect((document.querySelector<HTMLInputElement>('[data-testid="lhc-operator"]')!).value).toBe("Jane Doe");
    const submit = document.querySelector<HTMLButtonElement>('[data-testid="lhc-submit"]')!;
    expect(submit.disabled).toBe(true);

    // Duplicate existing herd name rejected.
    setInput("lhc-name", "main");
    expect(document.querySelector('[data-testid="lhc-name-err"]')?.textContent).toContain("already exists");
    expect(submit.disabled).toBe(true);

    // Invalid slug rejected.
    setInput("lhc-name", "Bad_Name");
    expect(document.querySelector('[data-testid="lhc-name-err"]')?.textContent).toContain("lowercase letters");
    expect(submit.disabled).toBe(true);

    // Valid slug enables create and shows preview.
    setInput("lhc-name", "review");
    expect(document.querySelector('[data-testid="lhc-name-err"]')).toBeNull();
    expect(document.querySelector('[data-testid="lhc-preview"]')?.textContent).toContain("Herd-review");
    expect(submit.disabled).toBe(false);
  });

  it("lets the user configure a custom fleet-config repo URL and checkout path", async () => {
    app = mount(LocalHerdCreate, { target: document.body, props: {} });
    await settle();

    document.querySelector<HTMLButtonElement>('[data-testid="lhc-edit-repo"]')!.click();
    flushSync();
    setInput("lhc-repo-url-input", "https://github.com/custom/fleet.git");
    setInput("lhc-repo-dir-input", "~/Github/custom-fleet");
    document.querySelector<HTMLButtonElement>('[data-testid="lhc-repo-save"]')!.click();
    await settle();

    expect(h.localHerdConfigSet).toHaveBeenCalledWith({
      repoUrl: "https://github.com/custom/fleet.git",
      repoDir: "~/Github/custom-fleet",
    });
    expect(document.querySelector('[data-testid="lhc-repo-bar"]')?.textContent).toContain("custom/fleet");
  });

  it("syncs repo on Pull latest click and creates herd with custom role subset and local or remote brain", async () => {
    const onCreated = vi.fn();
    app = mount(LocalHerdCreate, { target: document.body, props: { onCreated } });
    await settle();

    // Both local and remote brain options are available.
    const select = document.querySelector<HTMLSelectElement>('[data-testid="lhc-brain-select"]')!;
    expect(select.textContent).toContain("Local Dev Brain");
    expect(select.textContent).toContain("Team Brain");
    select.value = "brain:local-1";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    flushSync();

    // Trigger sync button.
    document.querySelector<HTMLButtonElement>('[data-testid="lhc-sync"]')!.click();
    await settle();
    expect(h.localHerdConfigSync).toHaveBeenCalledTimes(1);
    expect(document.querySelector('[data-testid="lhc-sync-msg"]')?.textContent).toBe("Already up to date.");

    // Uncheck Junior-Dev-1 so a subset roster is sent.
    document.querySelector<HTMLInputElement>('[data-testid="lhc-role-Junior-Dev-1"]')!.click();
    flushSync();

    // Pick "Start Herdr server" startup mode.
    document.querySelector<HTMLInputElement>('[data-testid="lhc-mode-server"]')!.click();
    flushSync();

    setInput("lhc-name", "review");
    document.querySelector<HTMLButtonElement>('[data-testid="lhc-submit"]')!.click();
    await settle();

    expect(h.localHerdCreate).toHaveBeenCalledWith({
      name: "review",
      operator: "Jane Doe",
      roles: ["Orchestrator", "Lead-Dev"],
      brainName: "Local-Dev-Brain",
      brainUrl: "http://127.0.0.1:8080/mcp",
      brainRequired: true,
      syncFirst: false,
      startServer: true,
      startTeam: false,
    });
    expect(onCreated).toHaveBeenCalledTimes(1);
    expect(document.querySelector('[data-testid="lhc-created"]')?.textContent).toContain("Herd-review");
  });
});
