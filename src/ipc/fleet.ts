import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/** One agent in a fleet's team (the "herd"). Mirrors `commands::fleet::FleetAgent`. */
export interface FleetAgent {
  name: string;
  /** idle | working | blocked | done | unknown */
  status: string;
  title: string;
  cwd: string;
  paneId: string;
}

/** The gbrain MCP server a fleet points at. Mirrors `commands::fleet::FleetBrain`. */
export interface FleetBrain {
  name: string;
  url: string;
  required: boolean;
  reachable: boolean;
  /** `claude mcp list` connected; null until the (slow, 5-min) probe has run. */
  mcpConnected: boolean | null;
}

/** The local inbox a herd reads/writes (`shared`, per-herd `<herd>/state/inbox`, or named). */
export interface FleetInbox {
  id: string;
  root: string;
  scope: "shared" | "herd" | "named" | string;
}

/** A live snapshot of one fleet. Mirrors `commands::fleet::FleetSnapshot`. */
export interface FleetSnapshot {
  name: string;
  session: string;
  serviceActive: boolean;
  brain: FleetBrain | null;
  agents: FleetAgent[];
  error: string | null;
  /** True when discovered locally under `$HOME/herd-*` (not over SSH). */
  local?: boolean;
  /** True when defined under `~/.config/herd/herds/<slug>.env` (managed via local fleet tools). */
  localManaged?: boolean;
  /** Resolved inbox metadata for a local herd. */
  inbox?: FleetInbox | null;
}

/** The cached bridge state. Mirrors `commands::fleet::FleetState`. */
export interface FleetState {
  host: string;
  mode: string;
  attachHost: string | null;
  settingsWarning: string | null;
  fleets: FleetSnapshot[];
  /** Epoch ms of the last successful read; 0 = never. */
  updatedAtMs: number;
  refreshing: boolean;
  lastError: string | null;
  localOnly?: boolean;
}

/** Read the cached fleet state (instant — the Rust refresher owns all local CLI reads and brain probes). */
export function fleetCached(): Promise<FleetState> {
  return invoke<FleetState>("fleet_cached");
}

/** Ask the refresher for an immediate read; poll `fleetCached` for the result. */
export function fleetRefreshNow(): Promise<void> {
  return invoke<void>("fleet_refresh_now");
}

/** Detailed live view of one agent's terminal (herdr `agent read`). */
export function herdAgentView(name: string, agent: string, lines = 60): Promise<string> {
  return invoke<string>("herd_agent_view", { name, agent, lines });
}

/** Why herdr thinks an agent is idle/working/blocked (`agent explain`). */
export function herdAgentExplain(name: string, agent: string): Promise<string> {
  return invoke<string>("herd_agent_explain", { name, agent });
}

/** Open an interactive attach to one agent in a new Warp tab (generated Warp Tab Config). */
export function herdOpenInWarp(name: string, agent: string): Promise<void> {
  return invoke<void>("herd_open_in_warp", { name, agent });
}

/** Open a whole herd (every agent in the fleet) as one Warp tab with a pane per agent. Returns the pane count. */
export function fleetOpenInWarp(name: string): Promise<number> {
  return invoke<number>("fleet_open_in_warp", { name });
}

export interface TerminalDataEvent {
  id: string;
  /** Base64-encoded raw PTY output bytes. */
  data: string;
}

export interface TerminalExitEvent {
  id: string;
  code: number | null;
}

/** Open an embedded PTY attached to one local agent (`HERDR_SESSION=... herdr agent attach <agent>`). */
export function herdTerminalOpen(
  name: string,
  agent: string,
  cols: number,
  rows: number,
): Promise<string> {
  return invoke<string>("herd_terminal_open", { name, agent, cols, rows });
}

/** Write UTF-8 input bytes (keystrokes/paste) to an embedded agent terminal session. */
export function herdTerminalWrite(id: string, data: string): Promise<void> {
  return invoke<void>("herd_terminal_write", { id, data });
}

/** Resize an embedded agent terminal PTY. */
export function herdTerminalResize(id: string, cols: number, rows: number): Promise<void> {
  return invoke<void>("herd_terminal_resize", { id, cols, rows });
}

/** Close and kill an embedded agent terminal session. */
export function herdTerminalClose(id: string): Promise<void> {
  return invoke<void>("herd_terminal_close", { id });
}

export function onTerminalData(cb: (payload: TerminalDataEvent) => void): Promise<UnlistenFn> {
  return listen<TerminalDataEvent>("terminal-data", (e) => cb(e.payload));
}

export function onTerminalExit(cb: (payload: TerminalExitEvent) => void): Promise<UnlistenFn> {
  return listen<TerminalExitEvent>("terminal-exit", (e) => cb(e.payload));
}

/** Decode a base64 string into raw bytes for lossless `Terminal.write(Uint8Array)`. */
export function decodeBase64(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

/** One role row from `<fleet-repo>/Teams/team.roles`. Mirrors `commands::fleet::provision::RosterRole`. */
export interface RosterRole {
  name: string;
  model: string;
  effort: string;
  fast: boolean;
  prompt: string;
}

/** Snapshot of the configured fleet-config repo checkout and defaults. Mirrors `LocalHerdConfigInfo`. */
export interface LocalHerdConfigInfo {
  repoSlug: string;
  repoUrl: string;
  repoDir: string;
  cloned: boolean;
  branch: string | null;
  headShort: string | null;
  dirty: boolean;
  roles: RosterRole[];
  defaultOperator: string;
  defaultBrainName: string;
  defaultBrainUrl: string;
  existingHerds: string[];
  herdrInstalled: boolean;
  claudeInstalled: boolean;
}

/** Input payload to save the fleet-config git repo URL and/or local checkout path. */
export interface SetLocalHerdConfigInput {
  repoUrl?: string | null;
  repoDir?: string | null;
}

/** Result of cloning or fast-forward pulling the configured fleet-config repo. Mirrors `SyncRepoResult`. */
export interface SyncRepoResult {
  config: LocalHerdConfigInfo;
  action: string;
  note: string;
}

/** Input payload for creating a local herd via `provision-local.sh`. Mirrors `CreateLocalHerdInput`. */
export interface CreateLocalHerdInput {
  name: string;
  operator: string;
  roles: string[] | null;
  brainName: string | null;
  brainUrl: string | null;
  brainRequired: boolean | null;
  syncFirst: boolean;
  startServer: boolean;
  startTeam: boolean;
}

/** Outcome of `local_herd_create`. Mirrors `CreateLocalHerdResult`. */
export interface CreateLocalHerdResult {
  name: string;
  session: string;
  homeDir: string;
  envPath: string;
  syncNote: string | null;
  startedServer: boolean;
  startedTeam: boolean;
  warnings: string[];
  output: string;
}

export type LocalHerdAction = "start" | "stop" | "team_up" | "team_down";

/** Outcome of `local_herd_action`. Mirrors `LocalHerdActionResult`. */
export interface LocalHerdActionResult {
  name: string;
  action: string;
  output: string;
}

/** Read fleet-config checkout info, default roster, and non-secret defaults. */
export function localHerdConfigGet(): Promise<LocalHerdConfigInfo> {
  return invoke<LocalHerdConfigInfo>("local_herd_config_get");
}

/** Save the fleet-config git repo URL and/or local checkout path under `$HOME`. */
export function localHerdConfigSet(input: SetLocalHerdConfigInput): Promise<LocalHerdConfigInfo> {
  return invoke<LocalHerdConfigInfo>("local_herd_config_set", { input });
}

/** Clone the configured fleet-config repo if absent, or fast-forward pull when clean. */
export function localHerdConfigSync(): Promise<SyncRepoResult> {
  return invoke<SyncRepoResult>("local_herd_config_sync");
}

/** Create a new local herd from the configured fleet-config repo. */
export function localHerdCreate(input: CreateLocalHerdInput): Promise<CreateLocalHerdResult> {
  return invoke<CreateLocalHerdResult>("local_herd_create", { input });
}

/** Run a closed lifecycle action (`start` | `stop` | `team_up` | `team_down`) on a managed local herd. */
export function localHerdAction(name: string, action: LocalHerdAction): Promise<LocalHerdActionResult> {
  return invoke<LocalHerdActionResult>("local_herd_action", { name, action });
}

/** Metadata about one discovered inbox root. Mirrors `commands::fleet::inbox::InboxDescriptor`. */
export interface InboxDescriptor {
  id: string;
  root: string;
  scope: "shared" | "herd" | "named" | string;
  exists: boolean;
  herds: string[];
  messageCount: number;
  unreadCount: number;
  openQuestionsCount: number;
}

/** One message in a local herd inbox. Mirrors `commands::fleet::inbox::InboxMessage`. */
export interface InboxMessage {
  inboxId?: string;
  id: string;
  thread: string;
  inReplyTo: string | null;
  from: string;
  to: string[];
  kind: string;
  subject: string;
  body: string;
  priority: string;
  needsReply: boolean;
  createdSec: number;
  recipientStates: Record<string, string>;
  unanswered: boolean;
}

/** Per-role/address mailbox & sent activity summary. Mirrors `commands::fleet::inbox::InboxBoxSummary`. */
export interface InboxBoxSummary {
  inboxId?: string;
  address: string;
  role: string;
  herd: string;
  sentCount: number;
  sentByKind: Record<string, number>;
  unreadCount: number;
  openCount: number;
  doneCount: number;
  openQuestionsCount: number;
  oldestUnreadSec: number | null;
  lastActivitySec: number | null;
}

/** One `herd-inbox tick` delivery log entry. Mirrors `commands::fleet::inbox::InboxTickEvent`. */
export interface InboxTickEvent {
  inboxId?: string;
  timestamp: string;
  address: string;
  detail: string;
  raw: string;
}

/** Strictly read-only snapshot of local herd inbox(es). Mirrors `LocalHerdInboxSnapshot`. */
export interface LocalHerdInboxSnapshot {
  activeInboxId?: string;
  inboxes?: InboxDescriptor[];
  inboxRoot: string;
  exists: boolean;
  hasLocalHerds: boolean;
  localHerds: string[];
  boxes: InboxBoxSummary[];
  messages: InboxMessage[];
  totalMessages: number;
  truncated: boolean;
  ticks: InboxTickEvent[];
  readAtMs: number;
}

/** Strictly read-only read of local herd inbox activity (all discovered inboxes, or one by ID). */
export function localHerdInboxRead(inboxId?: string | null): Promise<LocalHerdInboxSnapshot> {
  return invoke<LocalHerdInboxSnapshot>("local_herd_inbox_read", inboxId ? { inboxId } : {});
}

/** Input payload to switch a local herd's configured inbox (`shared`, `herd`, or `named`). */
export interface SetLocalHerdInboxInput {
  fleet: string;
  inboxId: string;
  mode?: "shared" | "herd" | "named" | null;
}

/** Result of switching a local herd's inbox. */
export interface SetLocalHerdInboxResult {
  fleet: string;
  inboxId: string;
  inboxRoot: string;
  scope: string;
  envPath: string;
  note: string | null;
}

/** Switch a local herd's inbox (`HERD_INBOX_ID`, `HERD_INBOX_ROOT`). */
export function localHerdInboxSet(input: SetLocalHerdInboxInput): Promise<SetLocalHerdInboxResult> {
  return invoke<SetLocalHerdInboxResult>("local_herd_inbox_set", { input });
}

/** Input payload to switch a local herd's configured brain (local loopback or remote HTTPS). */
export interface SetLocalHerdBrainInput {
  fleet: string;
  brainName: string;
  brainUrl: string;
  required: boolean;
}

/** Result of switching a local herd's brain. */
export interface SetLocalHerdBrainResult {
  fleet: string;
  brainName: string;
  brainUrl: string;
  required: boolean;
  envPath: string;
}

/** Switch a local herd's brain (`BRAIN_NAME`, `BRAIN_URL`, `BRAIN_REQUIRED`). */
export function localHerdBrainSet(input: SetLocalHerdBrainInput): Promise<SetLocalHerdBrainResult> {
  return invoke<SetLocalHerdBrainResult>("local_herd_brain_set", { input });
}
