// Typed wrappers for the register-once sync_* command surface (03-04, D-03). TS mirror of the
// sync-core `surface.rs` DTOs + sync-crypto `RecoveryKit`. Field names match the Rust serde output
// (snake_case); Tauri converts the snake_case command params to camelCase invoke keys.
//
// Secret posture (D-05/D-06/D-13): nothing token/key-shaped crosses here. The ONLY secret-bearing
// return is `RecoveryKit` from `enableSyncE2e` (D-08) — a passphrase-wrapped age identity (ciphertext),
// shown once. `kit`/`passphrase` are passed as params to `recoverSync`, never named into a command.
import { Channel, invoke } from "@tauri-apps/api/core";

/** Transport of a configured provider (D-15). snake_case to match `#[serde(rename_all="snake_case")]`. */
export type SyncProviderKind = "custom" | "git";

export interface SyncProviderSummary {
  id: string;
  name: string;
  kind: SyncProviderKind;
  /** Display endpoint (server base URL or git remote); null when unset. Never a token. */
  endpoint: string | null;
  is_default: boolean;
}

/** Secret-free provider config. Credentials never cross through config — they live in the keychain. */
export interface SyncProviderConfig {
  /** null when adding; the existing id when editing. */
  id: string | null;
  name: string;
  kind: SyncProviderKind;
  endpoint: string | null;
  make_default: boolean;
}

export interface SyncStatus {
  running: boolean;
  provider_id: string | null;
  /** Last successful sync, ISO 8601, or null if never. */
  last_sync: string | null;
  pending: number;
  conflicts: number;
}

export interface SyncRunReport {
  pushed: number;
  pulled: number;
  conflicts: number;
  deleted: number;
}

/** Progress streamed over the `syncNow` Channel. Tagged by `kind`; no plaintext content. */
export type SyncEvent =
  | { kind: "start"; total: number }
  | { kind: "progress"; done: number; total: number }
  | { kind: "conflict"; file_id: string; path: string }
  | { kind: "done"; report: SyncRunReport };

export interface ConflictEntry {
  file_id: string;
  /** Local plaintext conflict-copy path (client-side only; never sent to the server, D-06). */
  path: string;
  device: string;
  detected_at: string;
}

export interface E2eStatus {
  enabled: boolean;
  locked: boolean;
  device_enrolled: boolean;
}

/**
 * Show-once recovery kit (D-08): a passphrase-wrapped age identity. `wrapped_identity` is ciphertext
 * (byte array), never a bare secret — the single sanctioned secret-bearing value the sync surface
 * returns, from `enableSyncE2e` only.
 */
export interface RecoveryKit {
  header: string;
  wrapped_identity: number[];
}

/** Every sync command, exactly once. Must equal the sync_* lines of src-tauri/commands.list (D-03). */
export const SYNC_COMMANDS = [
  "sync_status",
  "sync_provider_list",
  "sync_provider_set",
  "sync_provider_remove",
  "sync_start",
  "sync_pause",
  "sync_now",
  "sync_conflicts_list",
  "sync_e2e_enable",
  "sync_e2e_status",
  "sync_recover",
  "sync_device_enroll",
] as const;

export type SyncCommand = (typeof SYNC_COMMANDS)[number];

export function syncStatus(): Promise<SyncStatus> {
  return invoke<SyncStatus>("sync_status");
}

export function listSyncProviders(): Promise<SyncProviderSummary[]> {
  return invoke<SyncProviderSummary[]>("sync_provider_list");
}

export function setSyncProvider(config: SyncProviderConfig): Promise<SyncProviderSummary> {
  return invoke<SyncProviderSummary>("sync_provider_set", { config });
}

export function removeSyncProvider(providerId: string): Promise<void> {
  return invoke<void>("sync_provider_remove", { providerId });
}

export function startSync(): Promise<void> {
  return invoke<void>("sync_start");
}

export function pauseSync(): Promise<void> {
  return invoke<void>("sync_pause");
}

/** Runs one sync pass; progress streams over a Channel. Resolves with the final run report. */
export function syncNow(onEvent: (event: SyncEvent) => void): Promise<SyncRunReport> {
  const channel = new Channel<SyncEvent>();
  channel.onmessage = onEvent;
  return invoke<SyncRunReport>("sync_now", { onEvent: channel });
}

export function listSyncConflicts(): Promise<ConflictEntry[]> {
  return invoke<ConflictEntry[]>("sync_conflicts_list");
}

/** Enables E2E and returns the show-once, passphrase-wrapped recovery kit (D-08). */
export function enableSyncE2e(): Promise<RecoveryKit> {
  return invoke<RecoveryKit>("sync_e2e_enable");
}

export function syncE2eStatus(): Promise<E2eStatus> {
  return invoke<E2eStatus>("sync_e2e_status");
}

/** Recovers E2E on a new device from the recovery kit + its passphrase (params, never stored). */
export function recoverSync(kit: string, passphrase: string): Promise<void> {
  return invoke<void>("sync_recover", { kit, passphrase });
}

export function enrollSyncDevice(): Promise<void> {
  return invoke<void>("sync_device_enroll");
}
