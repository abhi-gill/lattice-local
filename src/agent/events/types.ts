// Types for the append-only event log reader and its per-client weekly summary.
// Contract: docs/design/event-history.md section 9.1 (LCC-05, on ticket/LCC-05). Kept as written there.

export type EventSource = "mac" | "vps" | "git" | "board" | "github";
export type AgentStatus = "idle" | "working" | "blocked" | "done" | "unknown";
export type BridgeError = "ssh-unreachable" | "ssh-auth" | "remote-failed" | "parse";

interface Base {
  v: 1;
  id: string;
  ts: string; // ISO 8601 UTC, ms, "Z"
  src: EventSource;
  fleet: string | null;
  client?: string; // write-time hint only; never used for joins
  base?: true;
}

export type LatticeEvent =
  | (Base & { kind: "collector.start"; fleet: null; collector: string; app: string; every: number })
  | (Base & { kind: "collector.heartbeat"; fleet: null; collector: string })
  | (Base & { kind: "collector.stop"; fleet: null; collector: string; reason: "quit" | "disabled" })
  | (Base & { kind: "collector.capped"; fleet: null; collector: string })
  | (Base & { kind: "bridge.read"; fleet: null; ok: boolean; error?: BridgeError })
  | (Base & { kind: "fleet.service"; fleet: string; active: boolean })
  | (Base & { kind: "agent.state"; fleet: string; agent: string; from: AgentStatus | null; to: AgentStatus | null })
  | (Base & { kind: "brain.reachable"; fleet: string; brain: string; reachable: boolean })
  | (Base & { kind: "brain.mcp"; fleet: string; brain: string; connected: boolean })
  | (Base & { kind: "ticket.status"; board: string; ticket: string; from: string | null; to: string | null })
  | (Base & { kind: "release.published"; repo: string; tag: string; prerelease: boolean })
  | (Base & {
      kind: "deploy.status";
      repo: string;
      env: "staging" | "production";
      tag: string;
      state: "success" | "failure" | "error" | "inactive";
    });

export interface EventLogRead {
  /** Valid v1 events of known kinds, deduped by id, sorted by (ts, file order). */
  events: LatticeEvent[];
  quality: {
    lines: number; // newline-terminated lines read
    accepted: number;
    malformed: number; // not JSON, missing or ill-typed fields, a pattern violation
    duplicate: number; // same id as an earlier line
    unknownKind: number; // v1 but a kind this reader does not know
    newerVersion: number; // v is not 1
  };
  /** Texts over the 8 MiB file cap (5.4), skipped whole and counted here (LCC-05 0aff959, section 9.1). */
  oversizeFiles: number;
}

/** The registry fields the reader joins on (LCC-01's record). Brain events join on fleet and brain (9.3). */
export interface ClientKeys {
  slug: string;
  fleet: string;
  brain: string;
  repo: string;
  board: string;
}

export interface Interval {
  from: string;
  to: string;
}
export interface Gap extends Interval {
  reason: "collector-off" | "bridge-error" | "capped";
}

export interface WeeklyClientSummary {
  client: string;
  fleet: string;
  window: Interval; // [from, to)
  coverage: { observedMs: number; totalMs: number; gaps: Gap[] };
  fleetService: { upMs: number; downMs: number; unknownMs: number; wentDown: number };
  brain: { name: string; reachableMs: number; unreachableMs: number; unknownMs: number; lost: number } | null;
  agents: {
    blocked: { agent: string; episodes: { from: string; to: string | null; observedMs: number }[] }[]; // sorted by agent
    blockedEpisodes: number;
    blockedMs: number; // observed blocked time, all agents
    blockedNow: string[]; // blocked at window end
  };
  tickets: {
    moved: number; // distinct tickets with >= 1 transition in the window
    transitions: number;
    toDone: number;
    byTo: Record<string, number>;
    items: { board: string; ticket: string; from: string | null; to: string | null; ts: string; src: "git" | "board" }[];
  };
  releases: {
    inWindow: { repo: string; tag: string; ts: string; prerelease: boolean }[];
    last: { repo: string; tag: string; ts: string } | null; // latest seen with ts < window end, baselines included
  };
  deploys: Record<"staging" | "production", { success: number; failure: number }>; // failure counts failure + error
}
