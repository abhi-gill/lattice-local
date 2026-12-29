import { describe, it, expect } from "vitest";
import type { BrainSummary } from "../../ipc/brain-types";
import type { FleetState } from "../../ipc/fleet";
import {
  addBlocker,
  isLocalEndpoint,
  mergeBrains,
  normalizeEndpoint,
  parseBrainHealth,
  parseIdentity,
  parseIngestLog,
  parsePages,
  parseSchemaStats,
  relTime,
} from "./brains-model";

// Payloads captured from the real brains (2026-11-08).
const IDENTITY = `{"version":"0.60.37.0","engine":"postgres","page_count":10,"chunk_count":34,"last_sync_iso":null,"update_available":true,"latest_version":"0.60.609.0"}`;
const SCHEMA = `{"schema_version":1,"pack_identity":"gbrain-base-v2@1.2.0+6c7be06e","aggregate":{"source_id":"*","total_pages":10,"typed_pages":10,"untyped_pages":0,"undeclared_pages":0,"coverage":1,"by_type":[{"type":"project","count":4},{"type":"company","count":2},{"type":"note","count":2},{"type":"person","count":2}]},"per_source":[{"source_id":"default","total_pages":10}],"dead_prefixes":[]}`;
const HEALTH = `{"schema_version":1,"status":"ok","capacity":{"band":"ok","days":"over_365","max_pct_band":"<80","forecast":"available"},"write_failures":{"band":"1-9","active_blockers":"none","window_days":7},"unsearchable":{"band":"none","lower_bound":true},"ghost_pages":{"band":"none"},"sync_blocked":{"band":"none"},"host_command":["gbrain","doctor","--tier","ops","--json"]}`;
const PAGES = `[{"slug":"projects/agentic-stack","source_id":"default","type":"project","title":"agentic-stack","updated_at":"2026-11-08T03:05:17.630Z","updated_at_iso":"2026-11-08T03:05:17.630097Z"},{"slug":"companies/slack","type":"company","title":"Slack","updated_at":"2026-10-18T15:37:02.322Z"}]`;

const summary = (over: Partial<BrainSummary>): BrainSummary => ({
  id: "b1",
  name: "gbrain",
  endpoint: "https://brain.example.com/mcp",
  transport: "http",
  auth: "bearer",
  scopes: ["read"],
  enabled: true,
  presetId: "gbrain",
  allowPrivateNetwork: false,
  hasCredential: true,
  health: "connected",
  slotOverrides: {},
  ...over,
});

const fleetState = (): FleetState => ({
  host: "",
  mode: "local",
  attachHost: null,
  settingsWarning: null,
  updatedAtMs: 1,
  refreshing: false,
  lastError: null,
  fleets: [
    {
      name: "personal",
      session: "Herd-personal",
      serviceActive: true,
      local: true,
      agents: [],
      error: null,
      brain: { name: "gbrain", url: "https://brain.example.com/mcp/", required: false, reachable: true, mcpConnected: true },
    },
    {
      name: "team",
      session: "Herd-team",
      serviceActive: true,
      local: true,
      agents: [],
      error: null,
      brain: { name: "team-brain", url: "https://team-brain.example.com/mcp", required: true, reachable: true, mcpConnected: null },
    },
    {
      name: "lan",
      session: "Herd-lan",
      serviceActive: true,
      local: true,
      agents: [],
      error: null,
      brain: { name: "lan-brain", url: "http://laptop.local.test:1606/mcp", required: true, reachable: false, mcpConnected: false },
    },
  ],
});

describe("normalizeEndpoint", () => {
  it("lowercases the host and drops a trailing slash", () => {
    expect(normalizeEndpoint("https://Brain.Example.com/mcp/")).toBe("https://brain.example.com/mcp");
    expect(normalizeEndpoint("https://brain.example.com/mcp")).toBe("https://brain.example.com/mcp");
  });
});

describe("mergeBrains", () => {
  it("joins configured and fleet brains by endpoint; fleet-only brains are listed unconfigured", () => {
    const m = mergeBrains([summary({})], fleetState());
    expect(m.map((e) => e.name)).toEqual(["gbrain", "lan-brain", "team-brain"]);
    expect(m[0].configured?.id).toBe("b1");
    expect(m[0].fleets.map((f) => f.fleet)).toEqual(["personal"]);
    expect(m[1].configured).toBeNull();
    expect(m[1].fleets[0].reachable).toBe(false);
    expect(m[2].configured).toBeNull();
    expect(m[2].fleets[0]).toMatchObject({ fleet: "team", required: true, reachable: true });
  });

  it("works with no fleet state and no configured brains", () => {
    expect(mergeBrains([], null)).toEqual([]);
    expect(mergeBrains([summary({})], null)[0].fleets).toEqual([]);
  });

  it("merges local herds pointing at both remote HTTPS and locally running brains", () => {
    const fs = fleetState();
    fs.fleets.push(
      {
        name: "team-main",
        session: "Herd-team-main",
        serviceActive: true,
        local: true,
        agents: [],
        error: null,
        brain: { name: "team-brain", url: "https://team-brain.example.com/mcp", required: true, reachable: true, mcpConnected: true },
      },
      {
        name: "lab",
        session: "Herd-lab",
        serviceActive: true,
        local: true,
        agents: [],
        error: null,
        brain: { name: "local-brain", url: "http://127.0.0.1:8080/mcp", required: false, reachable: true, mcpConnected: null },
      },
    );
    const m = mergeBrains([summary({})], fs);
    const team = m.find((e) => e.name === "team-brain")!;
    expect(team.fleets.map((f) => [f.fleet, f.local])).toEqual([
      ["team", true],
      ["team-main", true],
    ]);
    const localBrain = m.find((e) => e.name === "local-brain")!;
    expect(localBrain.endpoint).toBe("http://127.0.0.1:8080/mcp");
    expect(localBrain.fleets[0]).toMatchObject({ fleet: "lab", local: true, reachable: true });
    expect(isLocalEndpoint(localBrain.endpoint)).toBe(true);
    expect(isLocalEndpoint(team.endpoint)).toBe(false);
    expect(addBlocker(localBrain.endpoint)).toBeNull();
  });

  it("keeps configured local stdio, local HTTP, and remote HTTPS brains together", () => {
    const remote = summary({ id: "r1", name: "remote-gbrain", endpoint: "https://brain.example.com/mcp" });
    const localHttp = summary({ id: "l1", name: "local-http", endpoint: "http://127.0.0.1:8080/mcp", allowPrivateNetwork: true });
    const localStdio = summary({ id: "l2", name: "local-stdio", endpoint: "stdio:gbrain", transport: "stdio" });
    const m = mergeBrains([remote, localHttp, localStdio], fleetState());
    expect(m.map((e) => e.name)).toEqual(["local-http", "local-stdio", "remote-gbrain", "lan-brain", "team-brain"]);
  });
});

describe("addBlocker", () => {
  it("flags plain http to a non-loopback host (the app's network policy)", () => {
    expect(addBlocker("http://laptop.local.test:1606/mcp")).toMatch(/https/);
    expect(addBlocker("https://team-brain.example.com/mcp")).toBeNull();
    expect(addBlocker("http://localhost:8080/mcp")).toBeNull();
    expect(addBlocker("nope")).toMatch(/valid/);
  });
});

describe("parsers (real payloads)", () => {
  it("identity", () => {
    expect(parseIdentity(IDENTITY)).toEqual({
      version: "0.60.37.0",
      engine: "postgres",
      pageCount: 10,
      chunkCount: 34,
      lastSync: null,
      updateAvailable: true,
      latestVersion: "0.60.609.0",
    });
    expect(parseIdentity("not json")).toBeNull();
  });

  it("schema stats, types sorted by count", () => {
    const s = parseSchemaStats(SCHEMA)!;
    expect(s.totalPages).toBe(10);
    expect(s.coverage).toBe(1);
    expect(s.byType[0]).toEqual({ type: "project", count: 4 });
    expect(s.sources).toBe(1);
    expect(parseSchemaStats("{}")).toBeNull();
  });

  it("health bands with tones", () => {
    const h = parseBrainHealth(HEALTH)!;
    expect(h.status).toBe("ok");
    expect(h.rows.map((r) => [r.label, r.band, r.tone])).toEqual([
      ["Write capacity", "ok", "ok"],
      ["Write failures", "1-9", "warn"],
      ["Unsearchable chunks", "none", "ok"],
      ["Ghost pages", "none", "ok"],
      ["Sync blocked", "none", "ok"],
    ]);
    expect(h.rows[0].detail).toBe("runway over 365");
    expect(h.rows[1].detail).toBe("last 7 days · blockers: none");
  });

  it("pages", () => {
    const p = parsePages(PAGES)!;
    expect(p).toHaveLength(2);
    expect(p[0]).toEqual({ slug: "projects/agentic-stack", title: "agentic-stack", type: "project", updatedAt: "2026-11-08T03:05:17.630097Z" });
    expect(p[1].updatedAt).toBe("2026-10-18T15:37:02.322Z");
  });

  it("ingest log (empty and generic entries)", () => {
    expect(parseIngestLog("[]")).toEqual([]);
    const l = parseIngestLog(`[{"created_at":"2026-11-01T00:00:00Z","source_type":"slack","summary":"3 messages"}]`)!;
    expect(l[0]).toEqual({ at: "2026-11-01T00:00:00Z", summary: "slack — 3 messages" });
    expect(parseIngestLog("oops")).toBeNull();
  });

  it("relTime", () => {
    const now = Date.parse("2026-11-08T12:00:00Z");
    expect(relTime("2026-11-08T11:59:30Z", now)).toBe("30s ago");
    expect(relTime("2026-11-08T09:00:00Z", now)).toBe("3h ago");
    expect(relTime(null, now)).toBe("—");
  });
});
