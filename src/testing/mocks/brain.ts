// Test-only mock of the 27 brain commands. Every command name has a handler; the ones without behavior yet
// reject with `[brain/not_implemented] <name>` so missing mocks fail loudly. Later UI plans extend `brainMock`.
// Credentials are never retained: the `value` argument is dropped on receipt and only `hasCredential` is kept.
import { BRAIN_COMMANDS } from "../../ipc/brain";
import type { BrainHealth, BrainItem, BrainPage, BrainPublicInfo, BrainReadResult, BrainSkill, PagesPage, BrainSearchEvent, BrainSummary, CapabilityProfile, NewBrain, PresetSummary, QueueItem, RememberReceipt } from "../../ipc/brain-types";
import { emitEvent, endChannel, registerMockCommand, sendChannelMessage, type MockHandler } from "../mock-ipc";
import type { Slot, SlotResolution, ToolInfo } from "../../ipc/brain-types";

const DROPPED = "<dropped>";
/** Argument names that could carry a secret; redacted before anything is recorded. */
const SECRET_ARGS = new Set(["value", "secret", "credential", "password"]);

/** How a mock brain answers search/recall: normal, cached-while-offline, failing, or never finishing until cancelled. */
export type BrainBehavior = "ok" | "offline-stale" | "error" | "slow";

export interface BrainMockState {
  /** brainId -> behavior for brain_search / brain_recall (default "ok"). */
  behavior: Record<string, BrainBehavior>;
  presets: PresetSummary[];
  brains: BrainSummary[];
  /** brainId -> whether a credential is stored (the value itself is never kept). */
  hasCredential: Record<string, boolean>;
  health: Record<string, BrainHealth>;
  capabilities: Record<string, CapabilityProfile>;
  queue: QueueItem[];
  /** brainId -> true while writes to that brain cannot be delivered (items stay pending). */
  writeOffline: Record<string, boolean>;
  nextQueueId: number;
  /** Answer of the simulated native "Run local program?" dialog for stdio adds (default true). */
  confirmStdio: boolean;
  /** Every received call; secret-like args are replaced with "<dropped>". */
  calls: Array<{ name: string; args: Record<string, unknown> }>;
  nextId: number;
  /** When true (default) a begun sign-in completes by itself; tests set false to stay in "waiting". */
  oauthAutoComplete: boolean;
}

const GBRAIN_PRESET: PresetSummary = {
  id: "gbrain",
  name: "gbrain",
  endpoint: "https://gbrain.example/mcp",
  auth: "bearer",
  scopes: ["read", "write"],
  slotMap: { search: "search", recall: "recall", remember: "remember", getPage: "get_page" },
};

const GBRAIN_TOOLS = ["search", "query", "recall", "remember", "entity", "get_page", "put_page", "append_page", "context_pack", "volunteer_context"];

const tool = (name: string): ToolInfo => ({ name, description: null, inputSchema: { type: "object" }, readOnlyHint: null });

/** gbrain-shaped profile for preset brains (no list_pages, no skills: research assumption A1), generic otherwise. */
function profileFor(b: BrainSummary): CapabilityProfile {
  if (b.presetId === "gbrain") {
    const slot = (s: Slot, t: string): SlotResolution => ({ slot: s, tool: t, source: b.slotOverrides[s] ? "override" : "preset", confirmed: true });
    const none = (s: Slot): SlotResolution => ({ slot: s, tool: null, source: "none", confirmed: false });
    return {
      brainId: b.id,
      tools: GBRAIN_TOOLS.map(tool),
      resources: [],
      prompts: [],
      slots: [slot("search", "search"), slot("recall", "recall"), slot("remember", "remember"), slot("getPage", "get_page"), none("listPages"), none("skills")],
    };
  }
  if (fullBrains.has(b.id)) return fullProfile(b);
  return {
    brainId: b.id,
    tools: [tool("search")],
    resources: [],
    prompts: [],
    slots: [
      b.slotOverrides.search
        ? { slot: "search", tool: b.slotOverrides.search, source: "override", confirmed: true }
        : { slot: "search", tool: "search", source: "suggested", confirmed: false },
    ],
  };
}

/** Brains seeded with `full: true`: a generic server exposing pages, skills and a write-capable tool. */
const fullBrains = new Set<string>();
const FULL_TOOLS: ToolInfo[] = [
  tool("search"),
  tool("list_pages"),
  tool("get_page"),
  tool("list_skills"),
  {
    name: "save_note",
    description: "Saves a note <b>permanently</b>",
    inputSchema: { type: "object", properties: { text: { type: "string", description: "<img src=x onerror=alert(1)>" } }, required: ["text"] },
    readOnlyHint: false,
  },
];
const FULL_SUGGEST: Partial<Record<Slot, string>> = { search: "search", listPages: "list_pages", getPage: "get_page", skills: "list_skills" };

function fullProfile(b: BrainSummary): CapabilityProfile {
  const slots: SlotResolution[] = (["search", "recall", "remember", "getPage", "listPages", "skills"] as Slot[]).map((slot) => {
    const o = b.slotOverrides[slot];
    if (o) return { slot, tool: o, source: "override", confirmed: true };
    const sug = FULL_SUGGEST[slot];
    return sug ? { slot, tool: sug, source: "suggested", confirmed: false } : { slot, tool: null, source: "none", confirmed: false };
  });
  return { brainId: b.id, tools: FULL_TOOLS, resources: [], prompts: [], slots };
}

export const brainMock: BrainMockState = {
  behavior: {},
  presets: [GBRAIN_PRESET],
  brains: [],
  hasCredential: {},
  health: {},
  capabilities: {},
  queue: [],
  writeOffline: {},
  nextQueueId: 1,
  confirmStdio: true,
  calls: [],
  nextId: 1,
  oauthAutoComplete: true,
};

export function resetBrainMock(): void {
  brainMock.behavior = {};
  streams.clear();
  fullBrains.clear();
  brainMock.presets = [GBRAIN_PRESET];
  brainMock.brains = [];
  brainMock.hasCredential = {};
  brainMock.health = {};
  brainMock.capabilities = {};
  brainMock.queue = [];
  brainMock.writeOffline = {};
  brainMock.nextQueueId = 1;
  brainMock.confirmStdio = true;
  brainMock.calls = [];
  brainMock.nextId = 1;
  brainMock.oauthAutoComplete = true;
  oauthWaiting.clear();
}

function redact(args: Record<string, unknown>): Record<string, unknown> {
  return Object.fromEntries(Object.entries(args).map(([k, v]) => [k, SECRET_ARGS.has(k) ? DROPPED : v]));
}

function find(brainId: unknown): BrainSummary {
  const b = brainMock.brains.find((x) => x.id === brainId);
  if (!b) throw "[brain/unknown] unknown brain";
  return b;
}

function healthOf(brainId: string, state: BrainHealth["state"]): BrainHealth {
  const h: BrainHealth = { brainId, state, detail: null, protocol: null };
  brainMock.health[brainId] = h;
  const b = brainMock.brains.find((x) => x.id === brainId);
  if (b) b.health = state;
  void emitEvent("brain:health", h);
  return h;
}

/** Credential-less bearer/oauth brains cannot connect; everything else can. */
function connectState(b: BrainSummary): BrainHealth["state"] {
  const has = brainMock.hasCredential[b.id] ?? false;
  return b.auth !== "none" && !has ? "authRequired" : "connected";
}

function originKey(url: string): string {
  try {
    const u = new URL(url);
    return `${u.protocol}//${u.hostname.toLowerCase()}:${u.port || (u.protocol === "https:" ? "443" : "80")}`;
  } catch {
    return url;
  }
}

const oauthWaiting = new Set<string>();

/** Completes a pending mock sign-in: the brain gets a (never-exposed) credential and connects. */
export function finishOAuth(brainId: string): void {
  if (!oauthWaiting.delete(brainId)) return;
  brainMock.hasCredential[brainId] = true;
  const b = brainMock.brains.find((x) => x.id === brainId);
  if (b) b.hasCredential = true;
  if (b) healthOf(brainId, "connected");
  void emitEvent("brain:auth", { brainId, phase: "success" });
}

export interface BrainSeed {
  name: string;
  preset?: string | null;
  auth?: BrainSummary["auth"];
  health?: BrainHealth["state"];
  hasCredential?: boolean;
  tools?: string[];
  behavior?: BrainBehavior;
  /** Generic brain that exposes pages, skills and a write tool (suggested mappings, remember unmapped). */
  full?: boolean;
  /** Local scopes (default: the preset's, else read only). */
  scopes?: Array<"read" | "write">;
  /** Writes to this brain stay pending until setWriteOnline(id, true). */
  writeOffline?: boolean;
  /** Seed a local-program (stdio) brain; its endpoint is the display label `stdio:<program>`. */
  stdio?: boolean;
  /** Pre-existing outbox rows. */
  queue?: Array<{ state: QueueItem["state"]; preview: string }>;
}

/** Test seed hook (window.__BRAINS__): pre-populates brains without emitting events. */
export function seedBrains(seeds: BrainSeed[]): void {
  for (const sd of seeds) {
    const id = `mock-${brainMock.nextId++}`;
    const preset = brainMock.presets.find((p) => p.id === sd.preset) ?? null;
    const b: BrainSummary = {
      id,
      name: sd.name,
      endpoint: sd.stdio ? "stdio:some-mcp" : (preset?.endpoint ?? "https://notes.example/mcp"),
      transport: sd.stdio ? "stdio" : "http",
      auth: sd.auth ?? preset?.auth ?? "bearer",
      scopes: sd.scopes ?? preset?.scopes ?? ["read"],
      enabled: true,
      presetId: preset?.id ?? null,
      allowPrivateNetwork: false,
      hasCredential: sd.hasCredential ?? sd.health === "connected",
      health: sd.health ?? "disconnected",
      slotOverrides: { ...(preset?.slotMap ?? {}) },
    };
    brainMock.brains.push(b);
    brainMock.hasCredential[id] = b.hasCredential;
    brainMock.health[id] = { brainId: id, state: b.health, detail: null, protocol: null };
    if (sd.full) fullBrains.add(id);
    const cap = profileFor(b);
    if (sd.tools) cap.tools = sd.tools.map(tool);
    brainMock.capabilities[id] = cap;
    if (sd.behavior) brainMock.behavior[id] = sd.behavior;
    if (sd.writeOffline) brainMock.writeOffline[id] = true;
    for (const q of sd.queue ?? []) enqueue(id, q.preview, q.state);
  }
}

// ---- remember / outbox -------------------------------------------------------------------------------------
function enqueue(brainId: string, preview: string, state: QueueItem["state"] = "pending"): QueueItem {
  const item: QueueItem = {
    id: brainMock.nextQueueId++,
    brainId,
    clientRequestId: `req-${brainMock.nextQueueId}`,
    tool: "remember",
    state,
    attempts: 0,
    lastError: null,
    createdAt: brainMock.nextQueueId,
    preview,
  };
  brainMock.queue.push(item);
  return item;
}

function queueChanged(brainId: string): void {
  void emitEvent("brain:queue-changed", { brainId });
}

/** Deliver pending rows of one brain unless it is flagged offline (oldest first). */
function deliver(brainId: string): void {
  if (brainMock.writeOffline[brainId]) return;
  let any = false;
  for (const q of brainMock.queue) {
    if (q.brainId === brainId && q.state === "pending") {
      q.state = "sent";
      any = true;
    }
  }
  if (any) queueChanged(brainId);
}

/** Test hook: flip a brain's write path on/off; going online delivers its pending rows. */
export function setWriteOnline(brainId: string, online: boolean): void {
  brainMock.writeOffline[brainId] = !online;
  if (online) deliver(brainId);
}

/** Same eligibility the Rust command enforces: Write scope plus a confirmed preset/override remember slot. */
function assertCanRemember(b: BrainSummary): void {
  if (!b.scopes.includes("write")) throw "[brain/scope] write not allowed";
  const slot = (brainMock.capabilities[b.id] ?? profileFor(b)).slots.find((s) => s.slot === "remember");
  const mapped = !!slot && slot.tool !== null && slot.confirmed && (slot.source === "preset" || slot.source === "override");
  if (!mapped) throw "[brain/invalid] no remember tool mapped";
}

// ---- read-only tool reads / public info ---------------------------------------------------------------------
/** Mirrors the Rust allowlist (reads::READ_TOOLS). */
export const MOCK_READ_TOOLS = [
  "get_brain_identity",
  "schema_stats",
  "get_brain_health",
  "list_pages",
  "get_ingest_log",
  "find_orphans",
  "sources_list",
  "get_tags",
  "whoami",
];

/** Same static checks as Rust: allowlisted tool, object args (null ok), at most 4096 bytes and 4 levels deep. */
function assertReadRequest(tool: unknown, args: unknown): void {
  if (typeof tool !== "string" || !MOCK_READ_TOOLS.includes(tool)) throw "[brain/invalid] invalid request: tool not allowed";
  if (args === null || args === undefined) return;
  if (typeof args !== "object" || Array.isArray(args)) throw "[brain/invalid] invalid request: arguments must be an object";
  if (new TextEncoder().encode(JSON.stringify(args)).length > 4096) throw "[brain/invalid] invalid request: arguments too large";
  const depth = (v: unknown): number => (v && typeof v === "object" ? 1 + Math.max(0, ...Object.values(v as object).map(depth)) : 0);
  if (depth(args) > 4) throw "[brain/invalid] invalid request: arguments too deep";
}

// ---- streamed search / recall ------------------------------------------------------------------------------
const SHARED_URI = "https://shared.example/doc";
const tick = (ms = 0): Promise<void> => new Promise((r) => setTimeout(r, ms));
const streams = new Map<number, { cancelled: boolean }>();
let nextSearchId = 1;

/** Deterministic rows per brain: three own pages, the second shares a URI with every other mock brain. */
function fixtureRows(b: BrainSummary, kind: "search" | "recall", query: string, stale: boolean): BrainItem[] {
  const base = { brainId: b.id, brainName: b.name, score: null, kind: kind === "search" ? ("search" as const) : ("fact" as const), stale, degraded: false };
  if (kind === "recall") {
    return [1, 2].map((n) => ({ ...base, id: `fact-${n}`, title: `${b.name} fact ${n}`, snippet: `Remembered about ${query} (${b.name} ${n})`, uri: null, rank: n }));
  }
  return [
    { ...base, id: "n1", title: `${b.name}: ${query} note`, snippet: `Own note about ${query} in ${b.name}`, uri: `lattice://${b.name}/n1`, rank: 1 },
    { ...base, id: "shared", title: `Shared doc`, snippet: `Shared reference (${b.name} copy)`, uri: SHARED_URI, rank: 2 },
    { ...base, id: "n3", title: `${b.name}: ${query} follow-up`, snippet: `Second note about ${query} in ${b.name}`, uri: `lattice://${b.name}/n3`, rank: 3 },
  ];
}

function streamRead(kind: "search" | "recall"): MockHandler {
  return (a) => {
    const ids = (Array.isArray(a.brainIds) ? a.brainIds : []).map(String);
    const targets = ids.map((id) => find(id)); // unknown id rejects before any event
    const channel = a.onEvent;
    const query = String(a.query ?? "");
    const sid = nextSearchId++;
    const ctl = { cancelled: false };
    streams.set(sid, ctl);
    const send = (e: BrainSearchEvent): void => sendChannelMessage(channel, e);
    const id = String(sid);
    void (async () => {
      await tick();
      await Promise.all(
        targets.map(async (b) => {
          send({ kind: "start", id, brainId: b.id });
          await tick();
          const mode = brainMock.behavior[b.id] ?? "ok";
          const fail = (error: string): void => send({ kind: "brainDone", id, brainId: b.id, ok: false, stale: false, degraded: false, error });
          if (mode === "slow") {
            while (!ctl.cancelled) await tick(15);
            return fail("[brain/cancelled]");
          }
          if (ctl.cancelled) return fail("[brain/cancelled]");
          if (mode === "error") return fail("[brain/offline]");
          const stale = mode === "offline-stale";
          send({ kind: "batch", id, brainId: b.id, items: fixtureRows(b, kind, query, stale) });
          send({ kind: "brainDone", id, brainId: b.id, ok: true, stale, degraded: false, error: null });
        }),
      );
      send({ kind: "done", id });
      endChannel(channel);
      streams.delete(sid);
    })();
    return sid;
  };
}

const behaviors: Partial<Record<(typeof BRAIN_COMMANDS)[number], MockHandler>> = {
  brain_preset_list: () => brainMock.presets,
  brain_list: () => brainMock.brains.map((b) => ({ ...b, hasCredential: brainMock.hasCredential[b.id] ?? false })),
  brain_add: (a) => {
    const n = a.input as NewBrain;
    if (typeof n.name !== "string" || n.name.trim() === "") throw "[brain/invalid] name is required";
    const preset = brainMock.presets.find((p) => p.id === n.presetId) ?? null;
    if (n.transport === "stdio") {
      // Mirrors Rust: a valid absolute command, then the native confirmation, before anything is stored.
      if (!n.stdio || !n.stdio.command.startsWith("/")) throw "[brain/invalid] invalid command";
      if (!brainMock.confirmStdio) throw "[brain/invalid] invalid request: local program not confirmed";
    }
    const id = `mock-${brainMock.nextId++}`;
    const summary: BrainSummary = {
      id,
      name: n.name,
      endpoint: n.transport === "stdio" ? `stdio:${n.stdio!.command.split(/[\\/]/).pop()}` : n.endpoint,
      transport: n.transport,
      auth: n.auth,
      scopes: n.scopes,
      enabled: true,
      presetId: n.presetId,
      allowPrivateNetwork: n.allowPrivateNetwork,
      hasCredential: false,
      health: "disconnected",
      slotOverrides: { ...(preset?.slotMap ?? {}) },
    };
    brainMock.brains.push(summary);
    brainMock.hasCredential[id] = false;
    brainMock.health[id] = { brainId: id, state: "disconnected", detail: null, protocol: null };
    return summary;
  },
  brain_update: (a) => {
    const b = find(a.brainId);
    const patch = a.patch as { endpoint?: string };
    if (b.transport === "stdio" && patch.endpoint !== undefined) throw "[brain/invalid] invalid request: a local program cannot be edited";
    // Mirrors the Rust rule (D-04): a different origin deletes the saved credential.
    if (patch.endpoint !== undefined && originKey(patch.endpoint) !== originKey(b.endpoint)) {
      brainMock.hasCredential[b.id] = false;
      b.hasCredential = false;
    }
    Object.assign(b, patch);
    return b;
  },
  brain_remove: (a) => {
    find(a.brainId);
    brainMock.brains = brainMock.brains.filter((b) => b.id !== a.brainId);
    delete brainMock.hasCredential[String(a.brainId)];
    delete brainMock.health[String(a.brainId)];
  },
  // The credential value is dropped here; only presence is stored.
  brain_set_credential: (a) => {
    find(a.brainId);
    brainMock.hasCredential[String(a.brainId)] = true;
    const b = find(a.brainId);
    b.hasCredential = true;
  },
  brain_clear_credential: (a) => {
    find(a.brainId);
    brainMock.hasCredential[String(a.brainId)] = false;
    const b = find(a.brainId);
    b.hasCredential = false;
  },
  brain_connect: (a) => {
    const b = find(a.brainId);
    const h = healthOf(b.id, connectState(b));
    if (h.state === "connected") {
      brainMock.capabilities[b.id] ??= profileFor(b);
      void emitEvent("brain:capabilities-changed", { brainId: b.id });
    }
    return h;
  },
  // Simulates the Rust flow: started, waiting, then success once the user "returns from the browser".
  // Cancelling while waiting ends the flow with a cancelled phase and no health change.
  brain_oauth_begin: async (a) => {
    const b = find(a.brainId);
    if (b.auth !== "oauth") throw "[brain/invalid] brain does not use oauth";
    oauthWaiting.add(b.id);
    await emitEvent("brain:auth", { brainId: b.id, phase: "started" });
    await emitEvent("brain:auth", { brainId: b.id, phase: "waiting" });
    if (brainMock.oauthAutoComplete) setTimeout(() => finishOAuth(b.id), 0);
  },
  brain_oauth_cancel: async (a) => {
    const b = find(a.brainId);
    if (!oauthWaiting.delete(b.id)) return;
    await emitEvent("brain:auth", { brainId: b.id, phase: "cancelled" });
  },
  brain_disconnect: (a) => {
    healthOf(find(a.brainId).id, "disconnected");
  },
  brain_test_connection: (a) => {
    const b = find(a.brainId);
    return healthOf(b.id, connectState(b));
  },
  brain_capabilities: (a) => {
    const b = find(a.brainId);
    if (b.health !== "connected") return { brainId: b.id, tools: [], resources: [], prompts: [], slots: [] } satisfies CapabilityProfile;
    return (brainMock.capabilities[b.id] ??= profileFor(b));
  },
  brain_slot_set: (a) => {
    const b = find(a.brainId);
    const slot = a.slot as Slot;
    // Mirrors D-06: a remember mapping is only accepted with explicit confirmation.
    if (slot === "remember" && a.tool && a.confirmed !== true) throw "[brain/invalid] remember mapping needs confirmation";
    const overrides = { ...b.slotOverrides };
    if (a.tool === null || a.tool === undefined) delete overrides[slot];
    else overrides[slot] = String(a.tool);
    b.slotOverrides = overrides;
    const cap = (brainMock.capabilities[b.id] = profileFor(b));
    void emitEvent("brain:capabilities-changed", { brainId: b.id });
    return cap;
  },
  brain_search: streamRead("search"),
  brain_recall: streamRead("recall"),
  brain_search_cancel: (a) => {
    const c = streams.get(Number(a.searchId));
    if (c) c.cancelled = true;
  },
  brain_pages_list: (a) => {
    const b = find(a.brainId);
    if (brainMock.behavior[b.id] === "error") throw "[brain/offline] offline";
    const second = a.cursor === "c2";
    const n = second ? [4, 5, 6] : [1, 2, 3];
    const res: PagesPage = {
      items: n.map((i) => ({ id: `p${i}`, title: i === 1 ? "<b>Page 1</b> <img src=x onerror=alert(1)>" : `Page ${i}`, uri: null })),
      nextCursor: second ? null : "c2",
      stale: brainMock.behavior[b.id] === "offline-stale",
    };
    return res;
  },
  brain_page_get: (a) => {
    const b = find(a.brainId);
    const id = String(a.pageId);
    const res: BrainPage = {
      id,
      title: `Title of ${id}`,
      body: `Body of ${id} in ${b.name}\n<script>window.__pwned = 1</script><img src=x onerror="window.__pwned = 1">`,
      uri: null,
      truncated: id === "p3",
      stale: brainMock.behavior[b.id] === "offline-stale",
    };
    return res;
  },
  brain_skills_list: (a) => {
    const b = find(a.brainId);
    const stale = brainMock.behavior[b.id] === "offline-stale";
    if (!fullBrains.has(b.id)) return [] satisfies BrainSkill[];
    return [
      { id: "s1", name: "Weekly review", description: "Summarise the week\nsecond line", body: null, stale },
      { id: "s2", name: "<i>Triage</i>", description: null, body: null, stale },
    ] satisfies BrainSkill[];
  },
  brain_skill_get: (a) => {
    find(a.brainId);
    const id = String(a.skillId);
    return { id, name: id, description: null, body: `Steps for ${id}\n<script>window.__pwned = 1</script>`, stale: false } satisfies BrainSkill;
  },
  brain_read: (a) => {
    assertReadRequest(a.tool, a.args);
    const b = find(a.brainId);
    if (!b.scopes.includes("read")) throw "[brain/scope] operation not permitted by brain scope";
    if (brainMock.behavior[b.id] === "error") throw "[brain/offline] brain unreachable";
    const tool = String(a.tool);
    const offered = (brainMock.capabilities[b.id] ?? profileFor(b)).tools.some((t) => t.name === tool);
    if (!offered) throw "[brain/invalid] invalid request: tool not offered by this brain";
    return { tool, text: `${tool} of ${b.name}\n${JSON.stringify(a.args ?? {})}`, isError: false, truncated: false, stale: false } satisfies BrainReadResult;
  },
  brain_public_info: (a) => {
    const b = find(a.brainId);
    if (b.transport === "stdio") throw "[brain/invalid] invalid request: not an http brain";
    if (brainMock.behavior[b.id] === "error") {
      return { endpoint: b.endpoint, health: null, authServers: [], scopesSupported: [], error: "health: unreachable" } satisfies BrainPublicInfo;
    }
    const origin = new URL(b.endpoint).origin;
    return {
      endpoint: b.endpoint,
      health: { status: "ok", version: "0.0.0-mock", engine: "postgres" },
      authServers: b.auth === "oauth" ? [`${origin}/`] : [],
      scopesSupported: b.auth === "oauth" ? ["read", "write"] : [],
      error: null,
    } satisfies BrainPublicInfo;
  },
  brain_queue_list: (a) => brainMock.queue.filter((q) => q.brainId === a.brainId).map((q) => ({ ...q })),
  brain_remember: (a) => {
    // Strictly one string id: an array (or anything else) is rejected before any lookup.
    if (typeof a.brainId !== "string" || a.brainId === "") throw "[brain/invalid] brainId must be a single non-empty string";
    const b = find(a.brainId);
    assertCanRemember(b);
    const text = typeof a.text === "string" ? a.text : "";
    if (text.trim() === "" || [...text].length > 100000) throw "[brain/invalid] text must be 1 to 100000 characters";
    const item = enqueue(b.id, text.slice(0, 200));
    queueChanged(b.id);
    // Queue-first: the receipt reports the durable pending row; delivery happens afterwards.
    setTimeout(() => deliver(b.id), 0);
    return { brainId: b.id, brainName: b.name, queueId: item.id, state: "pending" } satisfies RememberReceipt;
  },
  brain_queue_retry: (a) => {
    const b = find(a.brainId);
    const q = brainMock.queue.find((x) => x.id === a.queueId && x.brainId === b.id);
    if (!q) throw "[brain/invalid] no such queue item";
    if (q.state === "sending" || q.state === "sent" || q.state === "pending") throw "[brain/invalid] item cannot be retried";
    q.state = "pending";
    q.attempts = 0;
    queueChanged(b.id);
    setTimeout(() => deliver(b.id), 0);
  },
  brain_queue_discard: (a) => {
    const b = find(a.brainId);
    const q = brainMock.queue.find((x) => x.id === a.queueId && x.brainId === b.id);
    if (!q) throw "[brain/invalid] no such queue item";
    if (q.state === "sending") throw "[brain/invalid] item is being sent";
    brainMock.queue = brainMock.queue.filter((x) => x !== q);
    queueChanged(b.id);
  },
};

export const brainMockHandlers: Record<string, MockHandler> = {};

for (const name of BRAIN_COMMANDS) {
  const impl = behaviors[name];
  const handler: MockHandler = (args) => {
    brainMock.calls.push({ name, args: redact(args) });
    if (!impl) throw `[brain/not_implemented] ${name}`;
    return impl(args);
  };
  brainMockHandlers[name] = handler;
  registerMockCommand(name, handler);
}
