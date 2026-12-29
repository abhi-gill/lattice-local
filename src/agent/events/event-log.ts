// Pure, tolerant reader for the append-only event log. No IO: the caller passes the text of each weekly file.
// Contract and caps: docs/design/event-history.md sections 3, 4, 5.4 and 9.2 (LCC-05, on ticket/LCC-05).
import type { AgentStatus, BridgeError, EventLogRead, EventSource, LatticeEvent } from "./types";

export const LINE_CAP = 1024; // bytes per line (3.2)
export const FILE_CAP = 8 * 1024 * 1024; // bytes per weekly file, the read cap (5.4)

const encoder = new TextEncoder();
const byteLength = (s: string) => encoder.encode(s).length;

const AGENT_STATUS: readonly AgentStatus[] = ["idle", "working", "blocked", "done", "unknown"];
const BRIDGE_ERROR: readonly BridgeError[] = ["ssh-unreachable", "ssh-auth", "remote-failed", "parse"];
const TICKET_STATUS = ["todo", "in-progress", "blocked", "review", "done", "cancelled", "other"];
const SOURCES: readonly EventSource[] = ["mac", "vps", "git", "board", "github"];
const KINDS = [
  "collector.start",
  "collector.heartbeat",
  "collector.stop",
  "collector.capped",
  "bridge.read",
  "fleet.service",
  "agent.state",
  "brain.reachable",
  "brain.mcp",
  "ticket.status",
  "release.published",
  "deploy.status",
];

const KIND_PATTERN = /^[a-z]+(\.[a-z]+)+$/;
const ISO_MS = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/;
const NAME = /^[a-z0-9_-]{1,64}$/; // valid_name in src-tauri/src/commands/fleet.rs
const REPO = /^[A-Za-z0-9_.-]{1,100}\/[A-Za-z0-9_.-]{1,100}$/;
const TAG = /^[A-Za-z0-9_.+-]{1,64}$/;
const TICKET = /^[A-Za-z0-9_.-]{1,64}$/;
const COLLECTOR = /^[mv]\d+$/;
const APP = /^[0-9A-Za-z.+-]{1,32}$/;

// Keys section 6 says are never recorded. A line carrying one is malformed and dropped (LCC-05 0aff959, section 9.2 step 3).
const NEVER_RECORDED = [
  "title",
  "cwd",
  "foreground_cwd",
  "pane_id",
  "url",
  "token",
  "secret",
  "password",
  "credential",
  "message",
  "body",
  "description",
  "stderr",
  "author",
  "email",
  "notes",
  "note",
  "fee",
  "renewal",
];

type Obj = Record<string, unknown>;

const isObj = (v: unknown): v is Obj => typeof v === "object" && v !== null && !Array.isArray(v);
const isNull = (v: unknown) => v === null;
const oneOf = <T extends string>(v: unknown, set: readonly T[]): v is T => typeof v === "string" && set.includes(v as T);
const isBool = (v: unknown): v is boolean => typeof v === "boolean";
const isName = (v: unknown): v is string => typeof v === "string" && NAME.test(v);
const isNameOrNull = (v: unknown) => v === null || isName(v);
const isStr = (v: unknown, re: RegExp): v is string => typeof v === "string" && re.test(v);

function validBoard(v: unknown): v is string {
  if (typeof v !== "string" || v.length < 1 || v.length > 200) return false;
  if (v.startsWith("/") || v.includes("\\")) return false;
  return v.split("/").every((seg) => seg !== "" && seg !== "..");
}

function validIsoMs(v: unknown): v is string {
  if (typeof v !== "string" || !ISO_MS.test(v)) return false;
  return new Date(v).toISOString() === v;
}

// Envelope rules (3.1, 3.2). A failure makes the line malformed.
function validEnvelope(o: Obj): boolean {
  if (typeof o.id !== "string" || o.id.length < 1 || o.id.length > 200) return false;
  if (!validIsoMs(o.ts)) return false;
  if (!isStr(o.kind, KIND_PATTERN)) return false;
  if (!oneOf(o.src, SOURCES)) return false;
  if (!(o.fleet === null || isName(o.fleet))) return false;
  if ("client" in o && !isName(o.client)) return false;
  if ("base" in o && o.base !== true) return false;
  return true;
}

// Which sources a kind may come from (3.1: mac/vps observe the fleet, git/board are ticket sources, github is releases).
function sourceFits(kind: string, src: EventSource): boolean {
  if (kind === "ticket.status") return src === "git" || src === "board";
  if (kind === "release.published" || kind === "deploy.status") return src === "github";
  return src === "mac" || src === "vps";
}

// Kind-specific fields and patterns (section 2 and 3.2). Returns the typed event, or null when a rule fails.
function validKind(o: Obj): LatticeEvent | null {
  const base = {
    v: 1 as const,
    id: o.id as string,
    ts: o.ts as string,
    src: o.src as EventSource,
    fleet: o.fleet as string | null,
    ...("client" in o ? { client: o.client as string } : {}),
    ...("base" in o ? { base: true as const } : {}),
  };
  if (!sourceFits(o.kind as string, o.src as EventSource)) return null;

  switch (o.kind) {
    case "collector.start":
      if (!isNull(o.fleet) || !isStr(o.collector, COLLECTOR) || !isStr(o.app, APP)) return null;
      if (!Number.isInteger(o.every) || (o.every as number) < 1) return null;
      return { ...base, kind: o.kind, fleet: null, collector: o.collector, app: o.app, every: o.every as number };
    case "collector.heartbeat":
    case "collector.capped":
      if (!isNull(o.fleet) || !isStr(o.collector, COLLECTOR)) return null;
      return { ...base, kind: o.kind, fleet: null, collector: o.collector };
    case "collector.stop":
      if (!isNull(o.fleet) || !isStr(o.collector, COLLECTOR)) return null;
      if (o.reason !== "quit" && o.reason !== "disabled") return null;
      return { ...base, kind: o.kind, fleet: null, collector: o.collector, reason: o.reason };
    case "bridge.read":
      if (!isNull(o.fleet) || !isBool(o.ok)) return null;
      if ("error" in o && !oneOf(o.error, BRIDGE_ERROR)) return null;
      return {
        ...base,
        kind: o.kind,
        fleet: null,
        ok: o.ok,
        ...("error" in o ? { error: o.error as BridgeError } : {}),
      };
    case "fleet.service":
      if (!isName(o.fleet) || !isBool(o.active)) return null;
      return { ...base, kind: o.kind, fleet: o.fleet, active: o.active };
    case "agent.state":
      if (!isName(o.fleet) || !isName(o.agent)) return null;
      if (!(isNull(o.from) || oneOf(o.from, AGENT_STATUS))) return null;
      if (!(isNull(o.to) || oneOf(o.to, AGENT_STATUS))) return null;
      return { ...base, kind: o.kind, fleet: o.fleet, agent: o.agent, from: o.from as AgentStatus | null, to: o.to as AgentStatus | null };
    case "brain.reachable":
      if (!isName(o.fleet) || !isName(o.brain) || !isBool(o.reachable)) return null;
      return { ...base, kind: o.kind, fleet: o.fleet, brain: o.brain, reachable: o.reachable };
    case "brain.mcp":
      if (!isName(o.fleet) || !isName(o.brain) || !isBool(o.connected)) return null;
      return { ...base, kind: o.kind, fleet: o.fleet, brain: o.brain, connected: o.connected };
    case "ticket.status":
      if (!isNameOrNull(o.fleet) || !validBoard(o.board) || !isStr(o.ticket, TICKET)) return null;
      if (!(isNull(o.from) || oneOf(o.from, TICKET_STATUS))) return null;
      if (!(isNull(o.to) || oneOf(o.to, TICKET_STATUS))) return null;
      return { ...base, kind: o.kind, board: o.board, ticket: o.ticket, from: o.from as string | null, to: o.to as string | null };
    case "release.published":
      if (!isNameOrNull(o.fleet) || !isStr(o.repo, REPO) || !isStr(o.tag, TAG) || !isBool(o.prerelease)) return null;
      return { ...base, kind: o.kind, repo: o.repo, tag: o.tag, prerelease: o.prerelease };
    case "deploy.status":
      if (!isNameOrNull(o.fleet) || !isStr(o.repo, REPO) || !isStr(o.tag, TAG)) return null;
      if (o.env !== "staging" && o.env !== "production") return null;
      if (!oneOf(o.state, ["success", "failure", "error", "inactive"] as const)) return null;
      return { ...base, kind: o.kind, repo: o.repo, env: o.env, tag: o.tag, state: o.state };
    default:
      return null;
  }
}

type Outcome =
  | { kind: "malformed" }
  | { kind: "newerVersion" }
  | { kind: "duplicate" }
  | { kind: "unknownKind" }
  | { kind: "ok"; event: LatticeEvent };

// One line, in the order of 9.2: line cap, JSON object, v, never-recorded keys and envelope, kind, kind fields and src,
// then id dedupe. Dedupe is last: only a line that passed every check claims its id, so a malformed or unknown line
// can never hide a later valid copy (LCC-05 0aff959, section 9.2 step 6).
function readLine(line: string, seen: Set<string>): Outcome {
  if (byteLength(line) > LINE_CAP) return { kind: "malformed" };
  let parsed: unknown;
  try {
    parsed = JSON.parse(line);
  } catch {
    return { kind: "malformed" };
  }
  if (!isObj(parsed)) return { kind: "malformed" };
  if (parsed.v !== 1) return { kind: "newerVersion" };
  if (NEVER_RECORDED.some((k) => k in parsed)) return { kind: "malformed" };
  if (!validEnvelope(parsed)) return { kind: "malformed" };
  if (!KINDS.includes(parsed.kind as string)) return { kind: "unknownKind" };
  const event = validKind(parsed);
  if (!event) return { kind: "malformed" };
  if (seen.has(event.id)) return { kind: "duplicate" };
  seen.add(event.id);
  return { kind: "ok", event };
}

/**
 * Parse one or more weekly files, in the order given (file order). Never throws on a bad line: each bad line is counted.
 * A text over FILE_CAP is skipped whole and counted in oversizeFiles.
 */
export function parseEventLog(...texts: string[]): EventLogRead {
  const quality = { lines: 0, accepted: 0, malformed: 0, duplicate: 0, unknownKind: 0, newerVersion: 0 };
  const seen = new Set<string>();
  const kept: { event: LatticeEvent; at: number; order: number }[] = [];
  let oversizeFiles = 0;
  let order = 0;

  for (const text of texts) {
    if (byteLength(text) > FILE_CAP) {
      oversizeFiles++;
      continue;
    }
    const lines = text.split("\n");
    lines.pop(); // the final segment is "" (the file ends with \n) or a torn last line with no \n: not read, not counted (5.4)
    for (const line of lines) {
      quality.lines++;
      const out = readLine(line, seen);
      if (out.kind === "ok") {
        quality.accepted++;
        kept.push({ event: out.event, at: Date.parse(out.event.ts), order: order++ });
      } else if (out.kind === "malformed") quality.malformed++;
      else if (out.kind === "duplicate") quality.duplicate++;
      else if (out.kind === "unknownKind") quality.unknownKind++;
      else quality.newerVersion++;
    }
  }

  kept.sort((a, b) => a.at - b.at || a.order - b.order);
  return { events: kept.map((k) => k.event), quality, oversizeFiles };
}
