import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  BrainAuthEvent,
  BrainCapabilitiesChanged,
  BrainHealth,
  BrainPage,
  BrainPatch,
  BrainPublicInfo,
  BrainQueueChanged,
  BrainReadResult,
  BrainSearchEvent,
  BrainSkill,
  BrainSummary,
  CapabilityProfile,
  NewBrain,
  PagesPage,
  PresetSummary,
  QueueItem,
  RememberReceipt,
  Slot,
} from "./brain-types";

/** Every brain command, exactly once. Must equal the brain_* lines of src-tauri/commands.list. */
export const BRAIN_COMMANDS = [
  "brain_preset_list",
  "brain_list",
  "brain_add",
  "brain_update",
  "brain_remove",
  "brain_set_credential",
  "brain_clear_credential",
  "brain_connect",
  "brain_disconnect",
  "brain_test_connection",
  "brain_capabilities",
  "brain_slot_set",
  "brain_search",
  "brain_search_cancel",
  "brain_recall",
  "brain_pages_list",
  "brain_page_get",
  "brain_skills_list",
  "brain_skill_get",
  "brain_remember",
  "brain_queue_list",
  "brain_queue_retry",
  "brain_queue_discard",
  "brain_oauth_begin",
  "brain_oauth_cancel",
  "brain_read",
  "brain_public_info",
] as const;

export type BrainCommand = (typeof BRAIN_COMMANDS)[number];

export function listBrainPresets(): Promise<PresetSummary[]> {
  return invoke<PresetSummary[]>("brain_preset_list");
}

export function listBrains(): Promise<BrainSummary[]> {
  return invoke<BrainSummary[]>("brain_list");
}

export function addBrain(input: NewBrain): Promise<BrainSummary> {
  return invoke<BrainSummary>("brain_add", { input });
}

export function updateBrain(brainId: string, patch: BrainPatch): Promise<BrainSummary> {
  return invoke<BrainSummary>("brain_update", { brainId, patch });
}

export function removeBrain(brainId: string, confirmDiscardQueue: boolean): Promise<void> {
  return invoke<void>("brain_remove", { brainId, confirmDiscardQueue });
}

/** Write-only: stores the credential in the OS keychain. There is deliberately no way to read it back. */
export function setBrainCredential(brainId: string, value: string): Promise<void> {
  return invoke<void>("brain_set_credential", { brainId, value });
}

export function clearBrainCredential(brainId: string): Promise<void> {
  return invoke<void>("brain_clear_credential", { brainId });
}

export function connectBrain(brainId: string): Promise<BrainHealth> {
  return invoke<BrainHealth>("brain_connect", { brainId });
}

export function disconnectBrain(brainId: string): Promise<void> {
  return invoke<void>("brain_disconnect", { brainId });
}

export function testBrainConnection(brainId: string): Promise<BrainHealth> {
  return invoke<BrainHealth>("brain_test_connection", { brainId });
}

export function getBrainCapabilities(brainId: string): Promise<CapabilityProfile> {
  return invoke<CapabilityProfile>("brain_capabilities", { brainId });
}

export function setBrainSlot(brainId: string, slot: Slot, tool: string | null, confirmed: boolean): Promise<CapabilityProfile> {
  return invoke<CapabilityProfile>("brain_slot_set", { brainId, slot, tool, confirmed });
}

function streamed(
  command: "brain_search" | "brain_recall",
  brainIds: string[],
  query: string,
  limit: number,
  onEvent: (event: BrainSearchEvent) => void,
): Promise<number> {
  const channel = new Channel<BrainSearchEvent>();
  channel.onmessage = onEvent;
  return invoke<number>(command, { brainIds, query, limit, onEvent: channel });
}

/** Fan-out read across `brainIds`; results stream over a Channel. Resolves with the numeric search id. */
export function searchBrains(
  brainIds: string[],
  query: string,
  limit: number,
  onEvent: (event: BrainSearchEvent) => void,
): Promise<number> {
  return streamed("brain_search", brainIds, query, limit, onEvent);
}

export function cancelBrainSearch(searchId: number): Promise<void> {
  return invoke<void>("brain_search_cancel", { searchId });
}

export function recallBrains(
  brainIds: string[],
  query: string,
  limit: number,
  onEvent: (event: BrainSearchEvent) => void,
): Promise<number> {
  return streamed("brain_recall", brainIds, query, limit, onEvent);
}

export function listBrainPages(brainId: string, cursor?: string | null): Promise<PagesPage> {
  return invoke<PagesPage>("brain_pages_list", { brainId, cursor: cursor ?? null });
}

export function getBrainPage(brainId: string, pageId: string): Promise<BrainPage> {
  return invoke<BrainPage>("brain_page_get", { brainId, pageId });
}

export function listBrainSkills(brainId: string): Promise<BrainSkill[]> {
  return invoke<BrainSkill[]>("brain_skills_list", { brainId });
}

export function getBrainSkill(brainId: string, skillId: string): Promise<BrainSkill> {
  return invoke<BrainSkill>("brain_skill_get", { brainId, skillId });
}

/** Writes always target exactly one brain: a single string id, never an array. */
export function brainRemember(brainId: string, text: string, title?: string | null): Promise<RememberReceipt> {
  return invoke<RememberReceipt>("brain_remember", { brainId, text, title: title ?? null });
}

export function listBrainQueue(brainId: string): Promise<QueueItem[]> {
  return invoke<QueueItem[]>("brain_queue_list", { brainId });
}

export function retryBrainQueueItem(brainId: string, queueId: number): Promise<void> {
  return invoke<void>("brain_queue_retry", { brainId, queueId });
}

export function discardBrainQueueItem(brainId: string, queueId: number): Promise<void> {
  return invoke<void>("brain_queue_discard", { brainId, queueId });
}

export function beginBrainOAuth(brainId: string): Promise<void> {
  return invoke<void>("brain_oauth_begin", { brainId });
}

export function cancelBrainOAuth(brainId: string): Promise<void> {
  return invoke<void>("brain_oauth_cancel", { brainId });
}

/**
 * Read-only: calls one allowlisted, non-writing tool on exactly one brain. The tool must be on
 * the Rust allowlist and offered by that brain; `args` must be a small, shallow JSON object.
 */
export function brainRead(brainId: string, tool: string, args?: Record<string, unknown>): Promise<BrainReadResult> {
  return invoke<BrainReadResult>("brain_read", { brainId, tool, args: args ?? {} });
}

/** Public server info (health, advertised auth servers / scopes). No credential is ever sent. */
export function brainPublicInfo(brainId: string): Promise<BrainPublicInfo> {
  return invoke<BrainPublicInfo>("brain_public_info", { brainId });
}

type Unlisten = () => void;

function sub<T>(name: string, handler: (payload: T) => void): Promise<Unlisten> {
  return listen<T>(name, (e) => handler(e.payload));
}

export function onBrainHealth(handler: (p: BrainHealth) => void): Promise<Unlisten> {
  return sub("brain:health", handler);
}

export function onBrainQueueChanged(handler: (p: BrainQueueChanged) => void): Promise<Unlisten> {
  return sub("brain:queue-changed", handler);
}

export function onBrainCapabilitiesChanged(handler: (p: BrainCapabilitiesChanged) => void): Promise<Unlisten> {
  return sub("brain:capabilities-changed", handler);
}

export function onBrainAuth(handler: (p: BrainAuthEvent) => void): Promise<Unlisten> {
  return sub("brain:auth", handler);
}
