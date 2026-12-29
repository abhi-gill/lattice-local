import { Channel, invoke } from "@tauri-apps/api/core";

/** Every plugin broker command, exactly once. Must equal the plugin_* lines of src-tauri/commands.list. */
export const PLUGIN_COMMANDS = [
  "plugin_list",
  "plugin_install",
  "plugin_activate",
  "plugin_deactivate",
  "plugin_grants_get",
  "plugin_grants_set",
  "plugin_fs",
  "plugin_data",
  "plugin_exec",
  "plugin_http",
] as const;

export type PluginCommand = (typeof PLUGIN_COMMANDS)[number];

// ---- DTOs mirroring src-tauri/src/commands/plugins.rs (camelCase wire format). ----

export interface PluginSummary {
  id: string;
  name: string;
  version: string;
  installed: boolean;
  active: boolean;
  /** Honest per-plugin compatibility status (works / partial / unsupported). */
  compat: string;
}

/** Grant table: deny beats allow, unknown resource denies (D-05). Resources are opaque strings. */
export interface Grants {
  allow: string[];
  deny: string[];
}

/** Result of activatePlugin: the Rust-minted per-activation token, grants and base path (D-05). */
export interface Activation {
  token: string;
  grants: Grants;
  basePath: string;
}

export type FsOp =
  | { op: "read"; path: string }
  | { op: "write"; path: string; contents: string }
  | { op: "list"; path: string }
  | { op: "exists"; path: string }
  | { op: "mkdir"; path: string }
  | { op: "remove"; path: string }
  | { op: "rename"; from: string; to: string };

export interface FsOut {
  contents?: string;
  entries?: string[];
  exists?: boolean;
}

export type DataOp = { op: "get" } | { op: "save"; data: unknown };

export interface DataOut {
  data: unknown;
}

export type ExecOp =
  | { op: "spawn"; program: string; args: string[] }
  | { op: "git"; args: string[] }
  | { op: "kill"; child: number };

export type ExecEvent =
  | { kind: "stdout"; child: number; line: string }
  | { kind: "stderr"; child: number; line: string }
  | { kind: "exit"; child: number; code: number | null };

export interface HttpReq {
  method: string;
  url: string;
  headers?: [string, string][];
  body?: string | null;
}

export interface HttpResp {
  status: number;
  headers: [string, string][];
  body: string;
}

// ---- Typed wrappers, one per command. Identity for the brokers is the token, never a JS id (D-05). ----

export function listPlugins(): Promise<PluginSummary[]> {
  return invoke<PluginSummary[]>("plugin_list");
}

export function installPlugin(id: string): Promise<PluginSummary> {
  return invoke<PluginSummary>("plugin_install", { id });
}

/** Activate a curated plugin; Rust mints the per-activation token returned here. */
export function activatePlugin(id: string): Promise<Activation> {
  return invoke<Activation>("plugin_activate", { id });
}

export function deactivatePlugin(id: string): Promise<void> {
  return invoke<void>("plugin_deactivate", { id });
}

export function getPluginGrants(id: string): Promise<Grants> {
  return invoke<Grants>("plugin_grants_get", { id });
}

/** Grant elevation is native-confirmed (D-06): `confirmed` must be true for a widening change. */
export function setPluginGrants(id: string, grants: Grants, confirmed: boolean): Promise<Grants> {
  return invoke<Grants>("plugin_grants_set", { id, grants, confirmed });
}

/** Brokered filesystem effect, authenticated by the activation token (D-05/D-07). */
export function pluginFs(token: string, op: FsOp): Promise<FsOut> {
  return invoke<FsOut>("plugin_fs", { token, op });
}

/** Brokered plugin-data effect against the plugin's own data.json (D-09). */
export function pluginData(token: string, op: DataOp): Promise<DataOut> {
  return invoke<DataOut>("plugin_data", { token, op });
}

/** Brokered process effect; stdout/stderr/exit stream over the Channel. Resolves with the child id. */
export function pluginExec(token: string, op: ExecOp, onEvent: (event: ExecEvent) => void): Promise<number> {
  const channel = new Channel<ExecEvent>();
  channel.onmessage = onEvent;
  return invoke<number>("plugin_exec", { token, op, onEvent: channel });
}

/** Brokered HTTP effect (SSRF/DNS-pinned + host allow-list in Rust, D-07). */
export function pluginHttp(token: string, req: HttpReq): Promise<HttpResp> {
  return invoke<HttpResp>("plugin_http", { token, req });
}
