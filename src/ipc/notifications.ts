import { invoke } from "@tauri-apps/api/core";

/**
 * Notification channels (LCC-17): one ntfy server, four channels, each one topic. Mirrors `notify::NotificationsView` and
 * friends in Rust. It replaced the single-topic alert settings surface: those commands and their ipc module are gone, and
 * the Settings panel uses only these.
 *
 * The access credential is NOT part of any of this: it is written and cleared with the write-only `setSecret` /
 * `deleteSecret` under kind `NTFY_CREDENTIAL_KIND` and id `NotificationsView.credentialHost`, one per server as before,
 * and only `credentialSet` (a boolean) ever comes back. The notifier config file never holds a token either.
 */

/** Keychain kind of the ntfy access credential; the id is `NotificationsView.credentialHost`. */
export const NTFY_CREDENTIAL_KIND = "ntfy";

export type ChannelId = "attention" | "review" | "status" | "infra";

/** In display order. */
export const CHANNEL_IDS: readonly ChannelId[] = ["attention", "review", "status", "infra"];

export interface ChannelView {
  id: ChannelId;
  enabled: boolean;
  /** `[A-Za-z0-9_-]{1,64}`. */
  topic: string;
  /** The built-in topic name (`lattice-<id>`), for a placeholder and a reset. */
  defaultTopic: string;
  /** Default ntfy priority (1 to 5) of this channel's messages: attention 4, review 3, status 2, infra 2 (4 on failure). Read-only. */
  defaultPriority: number;
}

export interface NotificationsView {
  /** `https://host[:port][/path]`, or "" until one is saved; `http://` only for loopback, and then only with `allowPrivateNetwork`. */
  server: string;
  /** Allow a private or loopback address (a self-hosted ntfy). */
  allowPrivateNetwork: boolean;
  /** The keychain id for the credential (the server's host); null until a valid server is saved. */
  credentialHost: string | null;
  /** A credential is stored for `credentialHost`. A boolean: the value never reaches the webview. */
  credentialSet: boolean;
  /** The sender is running (a valid server and at least one enabled channel). */
  active: boolean;
  /** Always four entries, in `CHANNEL_IDS` order. */
  channels: ChannelView[];
}

export interface NotificationsServerInput {
  server: string;
  allowPrivateNetwork: boolean;
}

export interface NotificationsChannelInput {
  id: ChannelId;
  enabled: boolean;
  topic: string;
}

export interface NotificationsTestOutcome {
  ok: boolean;
  /** A short reason; names no secret, no topic and no URL. */
  message: string;
}

/** Mac only. The ntfy-macos config file Lattice writes, and the app around it. On other platforms `supported` is false. */
export interface NotifierStatus {
  supported: boolean;
  /** `~/.config/ntfy-macos/config.yml` as an absolute path ("" when unsupported). */
  configPath: string;
  configExists: boolean;
  /** One previous copy, `config.yml.bak`, exists. */
  backupExists: boolean;
  /** `/Applications/ntfy-macos.app` exists. */
  appInstalled: boolean;
  /** An `ntfy-macos` process is running. */
  running: boolean;
  /**
   * The notifier's keychain holds a token for the saved server. `null` when it was not asked (no server saved). A boolean
   * only: Rust asks the keychain whether an entry exists and never reads the token.
   */
  credentialPresent: boolean | null;
}

/** One step of the "Simulate blocked agent" check: a blocked alert (attention), then a cleared one (status). */
export interface NotificationsSimulateStep {
  channel: ChannelId;
  /** The step was sent. */
  ok: boolean;
  /** `sent`, or `not sent` and a short reason (the channel is off, or the send failed). Names no secret, no topic and no URL. */
  message: string;
}

export interface NotifierWriteOutcome {
  configPath: string;
  /** The previous file was kept as `.bak` (false when there was none to keep). */
  backedUp: boolean;
  /** The status after the write. */
  status: NotifierStatus;
}

/** The registry and server config. */
export function notificationsGet(): Promise<NotificationsView> {
  return invoke<NotificationsView>("notifications_get");
}

/** Validate in Rust, save, restart the sender. Rejects with the validation message (shown inline). */
export function notificationsServerSet(input: NotificationsServerInput): Promise<NotificationsView> {
  return invoke<NotificationsView>("notifications_server_set", { input });
}

/** Set one channel by id. Rejects with the validation message (a bad topic). */
export function notificationsChannelSet(input: NotificationsChannelInput): Promise<NotificationsView> {
  return invoke<NotificationsView>("notifications_channel_set", { input });
}

/**
 * Send one test message to a channel (even when disabled) with the saved server and the stored credential. A failed send
 * resolves with `ok: false`; it rejects only when no valid server is saved.
 */
export function notificationsTest(channel: ChannelId): Promise<NotificationsTestOutcome> {
  return invoke<NotificationsTestOutcome>("notifications_test", { channel });
}

/**
 * The "Simulate blocked agent" check: a real blocked alert on attention, then a real cleared alert on status, through the
 * saved server. One step per alert, in that order. Rejects only when no valid server is saved.
 */
export function notificationsSimulateBlocked(): Promise<NotificationsSimulateStep[]> {
  return invoke<NotificationsSimulateStep[]>("notifications_simulate_blocked");
}

/** Mac only: where the config is, whether a `.bak` exists, whether the app is installed and running, and the token presence. */
export function notifierStatus(): Promise<NotifierStatus> {
  return invoke<NotifierStatus>("notifier_status");
}

/** Mac only: write `~/.config/ntfy-macos/config.yml` from the saved server and channels, keeping one `.bak`. Hand edits are not kept. */
export function notifierConfigWrite(): Promise<NotifierWriteOutcome> {
  return invoke<NotifierWriteOutcome>("notifier_config_write");
}
