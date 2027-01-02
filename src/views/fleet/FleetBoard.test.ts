// Fleets view (FleetBoard): three fleet rows from a fixture, each one fleet card, one brain column and one herd column, with
// no connector element between them (LCC-26: the 2px bars that read as stray dashes are gone). The fleet IPC is mocked, so the
// test controls what the bridge answers; nothing reaches a server.
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { mount, unmount, flushSync, tick } from "svelte";
import type { FleetState } from "../../ipc/fleet";

const h = vi.hoisted(() => ({
  fleetCached: vi.fn(),
  fleetRefreshNow: vi.fn(),
  herdAgentView: vi.fn(),
  herdAgentExplain: vi.fn(),
  herdOpenInWarp: vi.fn(),
  fleetOpenInWarp: vi.fn(),
  localHerdConfigGet: vi.fn(),
  localHerdAction: vi.fn(),
  localHerdBrainSet: vi.fn(),
  localHerdInboxRead: vi.fn(),
  localHerdInboxSet: vi.fn(),
  listBrains: vi.fn(),
}));
vi.mock("../../ipc/fleet", async (orig) => ({
  ...(await orig<typeof import("../../ipc/fleet")>()),
  fleetCached: h.fleetCached,
  fleetRefreshNow: h.fleetRefreshNow,
  herdAgentView: h.herdAgentView,
  herdAgentExplain: h.herdAgentExplain,
  herdOpenInWarp: h.herdOpenInWarp,
  fleetOpenInWarp: h.fleetOpenInWarp,
  localHerdConfigGet: h.localHerdConfigGet,
  localHerdAction: h.localHerdAction,
  localHerdBrainSet: h.localHerdBrainSet,
  localHerdInboxRead: h.localHerdInboxRead,
  localHerdInboxSet: h.localHerdInboxSet,
}));
vi.mock("../../ipc/brain", async (orig) => ({
  ...(await orig<typeof import("../../ipc/brain")>()),
  listBrains: h.listBrains,
}));

import FleetBoard from "./FleetBoard.svelte";
// The component's own source, to guard the stylesheet itself (no connector rule or connector class is left).
import boardSource from "./FleetBoard.svelte?raw";

const agent = (name: string, status: string) => ({ name, status, title: name, cwd: `/work/${name}`, paneId: `p-${name}` });

/** Three local herd rows: healthy, unreachable brain, and server down. */
const FIXTURE: FleetState = {
  host: "",
  mode: "local",
  attachHost: null,
  settingsWarning: null,
  updatedAtMs: Date.now(),
  refreshing: false,
  lastError: null,
  fleets: [
    {
      name: "alpha",
      session: "Herd-alpha",
      serviceActive: true,
      local: true,
      localManaged: true,
      brain: { name: "brain-a", url: "https://brain-a.example.test/mcp", required: false, reachable: true, mcpConnected: true },
      agents: [agent("lead-dev", "working"), agent("intern-dev", "idle")],
      error: null,
    },
    {
      name: "bravo",
      session: "Herd-bravo",
      serviceActive: true,
      local: true,
      localManaged: true,
      brain: { name: "brain-b", url: "https://brain-b.example.test/mcp", required: true, reachable: false, mcpConnected: null },
      agents: [agent("orchestrator", "blocked")],
      error: null,
    },
    {
      name: "charlie",
      session: "Herd-charlie",
      serviceActive: false,
      local: true,
      localManaged: false,
      brain: null,
      agents: [],
      error: "herdr server not running",
    },
  ],
};

let app: ReturnType<typeof mount> | undefined;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    await tick();
  }
  flushSync();
}

beforeEach(() => {
  h.fleetCached.mockReset().mockResolvedValue(structuredClone(FIXTURE));
  h.fleetRefreshNow.mockReset().mockResolvedValue(undefined);
  h.localHerdConfigGet.mockReset().mockResolvedValue({
    repoSlug: "org/herd-fleet",
    repoUrl: "git@github.com:org/herd-fleet.git",
    repoDir: "/Users/test/Github/herd-fleet",
    cloned: true,
    branch: "main",
    headShort: "d819b10",
    dirty: false,
    roles: [],
    defaultOperator: "Jane Doe",
    defaultBrainName: "local-brain",
    defaultBrainUrl: "http://127.0.0.1:8080/mcp",
    existingHerds: [],
    herdrInstalled: true,
    claudeInstalled: true,
  });
  h.localHerdAction.mockReset().mockResolvedValue({ name: "main", action: "start", output: "ok" });
  h.localHerdBrainSet.mockReset().mockResolvedValue({
    fleet: "main",
    brainName: "local-dev",
    brainUrl: "http://127.0.0.1:8080/mcp",
    required: false,
    envPath: "/Users/test/.config/herd/herds/main.env",
  });
  h.localHerdInboxRead.mockReset().mockResolvedValue({
    activeInboxId: "all",
    inboxes: [
      { id: "shared", root: "/Users/test/.local/share/herd/inbox", scope: "shared", exists: true, herds: ["main"], messageCount: 1, unreadCount: 0, openQuestionsCount: 0 },
      { id: "flutter", root: "/Users/test/herd-flutter/state/inbox", scope: "herd", exists: true, herds: ["flutter"], messageCount: 2, unreadCount: 1, openQuestionsCount: 0 },
    ],
    inboxRoot: "2 inboxes",
    exists: true,
    hasLocalHerds: true,
    localHerds: ["main", "flutter"],
    boxes: [],
    messages: [],
    totalMessages: 3,
    truncated: false,
    ticks: [],
    readAtMs: Date.now(),
  });
  h.localHerdInboxSet.mockReset().mockResolvedValue({
    fleet: "main",
    inboxId: "client-alpha",
    inboxRoot: "/Users/test/.local/share/herd/inboxes/client-alpha",
    scope: "named",
    envPath: "/Users/test/.config/herd/herds/main.env",
    note: null,
  });
  h.listBrains.mockReset().mockResolvedValue([]);
});

afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

async function open(): Promise<HTMLElement[]> {
  app = mount(FleetBoard, { target: document.body, props: {} });
  await settle();
  return Array.from(document.querySelectorAll<HTMLElement>(".fcc-row"));
}

describe("Fleets view rows", () => {
  it("shows one row per fleet, each with a fleet card, a brain column and a herd column, in that order", async () => {
    const rows = await open();
    expect(rows.map((r) => r.getAttribute("aria-label"))).toEqual(["Fleet alpha", "Fleet bravo", "Fleet charlie"]);
    for (const row of rows) {
      const cols = Array.from(row.children) as HTMLElement[];
      expect(cols.map((c) => c.className.split(" ")[0])).toEqual(["fcc-fleet", "fcc-brain", "fcc-herd"]);
    }
  });

  it("has no connector element between the columns: the row's children are only the three cards", async () => {
    const rows = await open();
    expect(document.querySelectorAll(".fcc-link").length).toBe(0);
    for (const row of rows) {
      expect(row.children.length).toBe(3);
      for (const child of Array.from(row.children)) {
        expect(child.getAttribute("aria-hidden")).toBeNull();
        expect(child.tagName).toBe("DIV");
        expect(child.childElementCount).toBeGreaterThan(0);
      }
    }
  });

  it("keeps the brain URL and the herd agents in their columns", async () => {
    const rows = await open();
    const brainUrl = rows[0].querySelector(".brain-url");
    expect(brainUrl?.textContent).toBe("https://brain-a.example.test/mcp");
    expect(rows[0].querySelector(".fcc-herd")?.querySelectorAll(".fcc-agent").length).toBe(2);
    expect(rows[1].querySelector(".fcc-meta.err")?.textContent).toBe("unreachable");
    expect(rows[2].querySelector(".fcc-herd .fcc-meta.dim")?.textContent).toBe("herdr server not running");
  });

  it("offers the whole-herd Warp button only for fleets whose server is up and that have agents", async () => {
    await open();
    expect(document.querySelector('[data-testid="open-herd-alpha"]')).not.toBeNull();
    expect(document.querySelector('[data-testid="open-herd-bravo"]')).not.toBeNull();
    expect(document.querySelector('[data-testid="open-herd-charlie"]')).toBeNull();
  });

  it("badges local herds and locally running brains alongside remote HTTPS brains", async () => {
    h.fleetCached.mockResolvedValue({
      ...structuredClone(FIXTURE),
      fleets: [
        {
          name: "team-main",
          session: "Herd-team-main",
          serviceActive: true,
          local: true,
          brain: { name: "team-brain", url: "https://team.example.com/mcp", required: true, reachable: true, mcpConnected: true },
          agents: [agent("orchestrator", "idle")],
          error: null,
        },
        {
          name: "lab",
          session: "Herd-lab",
          serviceActive: true,
          local: true,
          brain: { name: "local-brain", url: "http://127.0.0.1:8080/mcp", required: false, reachable: true, mcpConnected: null },
          agents: [agent("dev", "working")],
          error: null,
        },
      ],
    });
    const rows = await open();
    expect(rows.map((r) => r.getAttribute("aria-label"))).toEqual(["Fleet team-main", "Fleet lab"]);
    expect(document.querySelector('[data-testid="local-fleet-team-main"]')?.textContent).toBe("local");
    expect(document.querySelector('[data-testid="local-brain-team-main"]')).toBeNull();
    expect(document.querySelector('[data-testid="local-fleet-lab"]')?.textContent).toBe("local");
    expect(document.querySelector('[data-testid="local-brain-lab"]')?.textContent).toBe("local");
    expect(document.querySelector(".fcc-sub")?.textContent?.trim()).toBe("2 local herds");
    expect(document.querySelector('[data-testid="open-bridge-settings"]')).toBeNull();
  });

  it("toggles + New local herd panel and renders Start / Start team / Stop actions on managed local herds", async () => {
    h.fleetCached.mockResolvedValue({
      ...structuredClone(FIXTURE),
      fleets: [
        {
          name: "stopped-herd",
          session: "Herd-stopped-herd",
          serviceActive: false,
          local: true,
          localManaged: true,
          brain: null,
          agents: [],
          error: "herdr server not running",
        },
        {
          name: "idle-herd",
          session: "Herd-idle-herd",
          serviceActive: true,
          local: true,
          localManaged: true,
          brain: null,
          agents: [],
          error: null,
        },
        {
          name: "active-herd",
          session: "Herd-active-herd",
          serviceActive: true,
          local: true,
          localManaged: true,
          brain: null,
          agents: [agent("orchestrator", "idle")],
          error: null,
        },
      ],
    });
    const rows = await open();
    expect(rows).toHaveLength(3);
    for (const row of rows) {
      expect(row.children.length).toBe(3);
    }

    expect(document.querySelector('[data-testid="local-start-stopped-herd"]')).not.toBeNull();
    expect(document.querySelector('[data-testid="local-team-up-idle-herd"]')).not.toBeNull();
    expect(document.querySelector('[data-testid="local-stop-idle-herd"]')).not.toBeNull();
    expect(document.querySelector('[data-testid="local-stop-active-herd"]')).not.toBeNull();

    document.querySelector<HTMLButtonElement>('[data-testid="local-start-stopped-herd"]')!.click();
    await settle();
    expect(h.localHerdAction).toHaveBeenCalledWith("stopped-herd", "start");

    expect(document.querySelector('[data-testid="local-herd-create"]')).toBeNull();
    document.querySelector<HTMLButtonElement>('[data-testid="open-local-herd-create"]')!.click();
    await settle();
    expect(document.querySelector('[data-testid="local-herd-create"]')).not.toBeNull();
  });

  it("shows Inbox jump button on local herds when onOpenInbox is provided", async () => {
    const onOpenInbox = vi.fn();
    h.fleetCached.mockResolvedValue({
      ...structuredClone(FIXTURE),
      fleets: [
        {
          name: "main",
          session: "Herd-main",
          serviceActive: true,
          local: true,
          localManaged: true,
          brain: null,
          agents: [agent("orchestrator", "idle")],
          error: null,
        },
      ],
    });
    app = mount(FleetBoard, { target: document.body, props: { onOpenInbox } });
    await settle();

    const rows = Array.from(document.querySelectorAll<HTMLElement>(".fcc-row"));
    expect(rows).toHaveLength(1);
    expect(rows[0].children.length).toBe(3);
    const localBtn = document.querySelector<HTMLButtonElement>('[data-testid="open-inbox-main"]')!;
    expect(localBtn).not.toBeNull();
    localBtn.click();
    expect(onOpenInbox).toHaveBeenCalledWith("main", null);
  });

  it("displays each local herd's inbox ID, jumps to that inbox, and switches to a named or dedicated inbox", async () => {
    const onOpenInbox = vi.fn();
    h.fleetCached.mockResolvedValue({
      ...structuredClone(FIXTURE),
      fleets: [
        {
          name: "flutter",
          session: "Herd-flutter",
          serviceActive: true,
          local: true,
          localManaged: false,
          brain: null,
          inbox: { id: "flutter", root: "/Users/test/herd-flutter/state/inbox", scope: "herd" },
          agents: [],
          error: null,
        },
        {
          name: "main",
          session: "Herd-main",
          serviceActive: true,
          local: true,
          localManaged: true,
          brain: null,
          inbox: { id: "shared", root: "/Users/test/.local/share/herd/inbox", scope: "shared" },
          agents: [],
          error: null,
        },
      ],
    });
    app = mount(FleetBoard, { target: document.body, props: { onOpenInbox } });
    await settle();

    const rows = Array.from(document.querySelectorAll<HTMLElement>(".fcc-row"));
    expect(rows).toHaveLength(2);
    for (const row of rows) expect(row.children.length).toBe(3);

    const flutterBadge = document.querySelector<HTMLButtonElement>('[data-testid="fleet-inbox-id-flutter"]')!;
    expect(flutterBadge.textContent?.trim()).toBe("flutter");
    expect(flutterBadge.classList.contains("local")).toBe(true);
    flutterBadge.click();
    expect(onOpenInbox).toHaveBeenCalledWith("flutter", "flutter");

    document.querySelector<HTMLButtonElement>('[data-testid="switch-inbox-main"]')!.click();
    await settle();
    const sel = document.querySelector<HTMLSelectElement>('[data-testid="switch-inbox-select-main"]')!;
    expect(sel.textContent).toContain("shared (default)");
    expect(sel.textContent).toContain("flutter (herd)");
    sel.value = "__custom__";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    flushSync();

    const input = document.querySelector<HTMLInputElement>('[data-testid="switch-inbox-id-main"]')!;
    input.value = "client-alpha";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    flushSync();

    document.querySelector<HTMLButtonElement>('[data-testid="switch-inbox-save-main"]')!.click();
    await settle();
    expect(h.localHerdInboxSet).toHaveBeenCalledWith({
      fleet: "main",
      inboxId: "client-alpha",
      mode: "named",
    });
    expect(document.querySelector('[data-testid="switch-inbox-msg-main"]')?.textContent).toContain("inbox → client-alpha");
  });

  it("renders per-herd Switch button on local herds and saves local/remote brain switches", async () => {
    h.listBrains.mockResolvedValue([
      {
        id: "b-local",
        name: "local-dev",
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
        id: "b-remote",
        name: "team-brain",
        endpoint: "https://team.example.com/mcp",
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
    ]);
    h.fleetCached.mockResolvedValue({
      ...structuredClone(FIXTURE),
      fleets: [
        {
          name: "main",
          session: "Herd-main",
          serviceActive: true,
          local: true,
          localManaged: true,
          brain: { name: "team-brain", url: "https://team.example.com/mcp", required: true, reachable: true, mcpConnected: true },
          agents: [],
          error: null,
        },
      ],
    });
    const rows = await open();
    expect(rows).toHaveLength(1);
    expect(rows[0].children.length).toBe(3);

    document.querySelector<HTMLButtonElement>('[data-testid="switch-brain-main"]')!.click();
    await settle();
    const sel = document.querySelector<HTMLSelectElement>('[data-testid="switch-brain-select-main"]')!;
    expect(sel.textContent).toContain("local-dev (local)");
    expect(sel.textContent).toContain("team-brain (remote)");

    sel.value = "http://127.0.0.1:8080/mcp";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    const req = document.querySelector<HTMLInputElement>('[data-testid="switch-brain-required-main"]')!;
    req.click();
    flushSync();

    document.querySelector<HTMLButtonElement>('[data-testid="switch-brain-save-main"]')!.click();
    await settle();
    expect(h.localHerdBrainSet).toHaveBeenCalledWith({
      fleet: "main",
      brainName: "local-dev",
      brainUrl: "http://127.0.0.1:8080/mcp",
      required: false,
    });
    expect(document.querySelector('[data-testid="switch-brain-msg-main"]')?.textContent).toContain("switched to local-dev");
  });

  it("opens the agent drawer side-by-side inside .fleet-cc with Expand/Split toggle", async () => {
    h.herdAgentView.mockResolvedValue("agent snapshot output");
    h.fleetCached.mockResolvedValue({
      updatedAtMs: Date.now(),
      refreshing: false,
      lastError: null,
      fleets: [
        {
          name: "main",
          session: "Herd-main",
          serviceActive: true,
          local: true,
          localManaged: true,
          brain: null,
          agents: [agent("lead-dev", "idle")],
          error: null,
        },
      ],
    });
    await open();

    const board = document.querySelector<HTMLElement>('[data-testid="fleet-board"]')!;
    const agentBtn = document.querySelector<HTMLButtonElement>(".fcc-agent")!;
    agentBtn.click();
    await settle();

    const drawer = board.querySelector<HTMLElement>('[data-testid="agent-drawer"]')!;
    expect(drawer).not.toBeNull();
    expect(document.querySelector(".fcc-drawer-scrim")).toBeNull();
    expect(agentBtn.classList.contains("selected")).toBe(true);
    expect(drawer.querySelector('[data-testid="drill-tab-terminal"]')).not.toBeNull();

    const expandBtn = drawer.querySelector<HTMLButtonElement>('[data-testid="drawer-expand"]')!;
    expect(expandBtn.textContent?.trim()).toBe("Expand");
    expandBtn.click();
    flushSync();
    expect(board.classList.contains("drawer-expanded")).toBe(true);
    expect(expandBtn.textContent?.trim()).toBe("Split");

    expandBtn.click();
    flushSync();
    expect(board.classList.contains("drawer-expanded")).toBe(false);
    expect(expandBtn.textContent?.trim()).toBe("Expand");

    drawer.querySelector<HTMLButtonElement>('button[aria-label="Close"]')!.click();
    flushSync();
    expect(board.classList.contains("drawer-expanded")).toBe(false);
    expect(document.querySelector('[data-testid="agent-drawer"]')).toBeNull();
  });
});

describe("Fleets view stylesheet", () => {
  it("has no connector rule or connector class left: the dashes are not drawn anywhere", () => {
    expect(boardSource).not.toMatch(/\.fcc-link\s*\{/);
    expect(boardSource).not.toMatch(/class="fcc-link"/);
    expect(boardSource).not.toMatch(/fcc-link(?!-btn)/);
  });

  it("separates the columns with a gap, not with a connector column", () => {
    expect(boardSource).toMatch(/grid-template-columns:\s*minmax\(170px, 210px\) minmax\(190px, 250px\) minmax\(0, 1fr\);/);
    expect(boardSource).toMatch(/column-gap:\s*18px;/);
  });
});
