// TS mirror of the brain-client IPC DTOs (src-tauri/crates/brain-client types.rs and config.rs).
// All camelCase. Nothing here can carry a credential value: the only credential flag is `hasCredential`.

export type Slot = "search" | "recall" | "remember" | "getPage" | "listPages" | "skills";
export type Health = "disconnected" | "connecting" | "connected" | "authRequired" | "offline" | "error";
export type Transport = "http" | "stdio";
export type AuthKind = "none" | "bearer" | "oauth";
export type LocalScope = "read" | "write";
export type Lifecycle = "auto" | "initialize" | "discover";
export type ItemKind = "search" | "fact" | "page" | "skill";
export type SlotSource = "override" | "preset" | "suggested" | "resourceFallback" | "promptFallback" | "none";
export type QueueState = "pending" | "sending" | "sent" | "failed" | "uncertain" | "held" | "blocked_auth";

export interface StdioSpec {
  command: string;
  args: string[];
  /** Name of the env var that receives the credential at spawn; never its value. */
  credentialEnv: string | null;
}

export interface BrainHealth {
  brainId: string;
  state: Health;
  detail: string | null;
  protocol: string | null;
}

export interface BrainSummary {
  id: string;
  name: string;
  endpoint: string;
  transport: Transport;
  auth: AuthKind;
  scopes: LocalScope[];
  enabled: boolean;
  presetId: string | null;
  allowPrivateNetwork: boolean;
  hasCredential: boolean;
  health: Health;
  slotOverrides: Partial<Record<Slot, string>>;
}

export interface NewBrain {
  name: string;
  endpoint: string;
  transport: Transport;
  auth: AuthKind;
  scopes: LocalScope[];
  oauthScopes: string[];
  presetId: string | null;
  allowPrivateNetwork: boolean;
  stdio: StdioSpec | null;
}

/** Partial update; cannot carry an id or transport. Omitted keys are left unchanged. */
export interface BrainPatch {
  name?: string;
  endpoint?: string;
  auth?: AuthKind;
  scopes?: LocalScope[];
  oauthScopes?: string[];
  enabled?: boolean;
  slotOverrides?: Partial<Record<Slot, string>>;
  lifecycle?: Lifecycle;
  allowPrivateNetwork?: boolean;
}

export interface BrainItem {
  brainId: string;
  brainName: string;
  id: string;
  title: string;
  snippet: string;
  uri: string | null;
  score: number | null;
  rank: number;
  kind: ItemKind;
  stale: boolean;
  degraded: boolean;
}

export type BrainSearchEvent =
  | { kind: "start"; id: string; brainId: string }
  | { kind: "batch"; id: string; brainId: string; items: BrainItem[] }
  | { kind: "brainDone"; id: string; brainId: string; ok: boolean; stale: boolean; degraded: boolean; error: string | null }
  | { kind: "done"; id: string };

export interface ToolInfo {
  name: string;
  description: string | null;
  inputSchema: unknown;
  readOnlyHint: boolean | null;
}

export interface ResourceInfo {
  uri: string;
  name: string;
  description: string | null;
}

export interface PromptInfo {
  name: string;
  description: string | null;
}

export interface SlotResolution {
  slot: Slot;
  tool: string | null;
  source: SlotSource;
  confirmed: boolean;
}

export interface CapabilityProfile {
  brainId: string;
  tools: ToolInfo[];
  resources: ResourceInfo[];
  prompts: PromptInfo[];
  slots: SlotResolution[];
}

export interface QueueItem {
  id: number;
  brainId: string;
  clientRequestId: string;
  tool: string;
  state: QueueState;
  attempts: number;
  lastError: string | null;
  createdAt: number;
  preview: string;
}

export interface RememberReceipt {
  brainId: string;
  brainName: string;
  queueId: number;
  state: QueueState;
}

export interface PageRef {
  id: string;
  title: string;
  uri: string | null;
}

export interface PagesPage {
  items: PageRef[];
  nextCursor: string | null;
  stale: boolean;
}

export interface BrainPage {
  id: string;
  title: string;
  body: string;
  uri: string | null;
  truncated: boolean;
  stale: boolean;
}

export interface BrainSkill {
  id: string;
  name: string;
  description: string | null;
  body: string | null;
  stale: boolean;
}

/** Result of one allowlisted read-only tool call (`brain_read`): scrubbed, capped text only. */
export interface BrainReadResult {
  tool: string;
  text: string;
  isError: boolean;
  truncated: boolean;
  stale: boolean;
}

export interface PublicHealth {
  status: string;
  version: string | null;
  engine: string | null;
}

/** Unauthenticated public server info (`brain_public_info`); probe failures land in `error`. */
export interface BrainPublicInfo {
  endpoint: string;
  health: PublicHealth | null;
  authServers: string[];
  scopesSupported: string[];
  error: string | null;
}

export interface PresetSummary {
  id: string;
  name: string;
  endpoint: string;
  auth: AuthKind;
  scopes: LocalScope[];
  slotMap: Partial<Record<Slot, string>>;
}

export type BrainErrorCode =
  | "auth_required"
  | "unknown"
  | "scope"
  | "endpoint_blocked"
  | "offline"
  | "invalid"
  | "not_implemented"
  | "internal";

const CODES: readonly string[] = [
  "auth_required",
  "unknown",
  "scope",
  "endpoint_blocked",
  "offline",
  "invalid",
  "not_implemented",
  "internal",
];

/** Parse the `[brain/<code>] message` string Rust rejects with. Anything else maps to code "unknown_error". */
export function parseBrainError(e: unknown): { code: BrainErrorCode | "unknown_error"; message: string } {
  const raw = e instanceof Error ? e.message : typeof e === "string" ? e : String(e);
  const m = /^\[brain\/([a-z_]+)\]\s*(.*)$/s.exec(raw);
  if (m && CODES.includes(m[1])) return { code: m[1] as BrainErrorCode, message: m[2] };
  return { code: "unknown_error", message: raw };
}

/** Mirrors the Rust `brain:auth` event: only the brain id and a phase word, never a token. */
export type AuthPhase = "started" | "waiting" | "success" | "failed" | "cancelled";

export interface BrainAuthEvent {
  brainId: string;
  phase: AuthPhase;
}

export interface BrainQueueChanged {
  brainId: string;
}

export interface BrainCapabilitiesChanged {
  brainId: string;
}
