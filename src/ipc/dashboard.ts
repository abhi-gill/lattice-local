// Webview side of the Brains dashboard commands (LCC-30, option A1). The control-center password has a setter and a clear and
// nothing that reads it back; `status` carries only booleans. Failures arrive as `[dashboard/<code>] <fixed message>`.
import { invoke } from "@tauri-apps/api/core";
import type { DashboardError, DashboardSnapshot, DashboardSource, DashPoint, Days, ListKind, ListPage } from "../views/brains/dashboard/dashboard-types";

/** Every dashboard command, exactly once. Must equal the dashboard_* lines of src-tauri/commands.list. */
export const DASHBOARD_COMMANDS = [
  "dashboard_status",
  "dashboard_url_set",
  "dashboard_password_set",
  "dashboard_password_clear",
  "dashboard_get",
  "dashboard_refresh",
  "dashboard_history",
  "dashboard_list",
] as const;

/** What the page may know about one brain's control-center setup (mirrors Rust `DashboardStatus`). No password, no cookie. */
export interface DashboardStatus {
  /** A control-center URL is set. A brain without one shows its MCP view only. */
  configured: boolean;
  url: string | null;
  /** A password is saved in the keychain. A boolean: there is no way to read it. */
  passwordSet: boolean;
  /** A login session is held in memory right now. */
  signedIn: boolean;
  /** Why logins are stopped (`bad_password` until the password changes, `rate_limited` for the window), or null. */
  blocked: string | null;
}

/** The settings calls. The password goes in (`passwordSet`) and never comes back. */
export interface DashboardSettings {
  status(brainId: string): Promise<DashboardStatus>;
  urlSet(brainId: string, url: string): Promise<DashboardStatus>;
  passwordSet(brainId: string, value: string): Promise<DashboardStatus>;
  passwordClear(brainId: string): Promise<DashboardStatus>;
}

/** `[dashboard/<code>] message` (or an error object with a code) to a `DashboardError`; anything else is `unknown`. */
export function parseDashboardError(e: unknown): DashboardError {
  if (typeof e === "object" && e !== null && "code" in e && typeof (e as { code: unknown }).code === "string") {
    return { code: (e as { code: string }).code };
  }
  const raw = e instanceof Error ? e.message : typeof e === "string" ? e : "";
  const m = /^\[dashboard\/([a-z_]+)\]/.exec(raw);
  return { code: m ? m[1] : "unknown" };
}

async function call<T>(cmd: (typeof DASHBOARD_COMMANDS)[number], args: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    throw parseDashboardError(e);
  }
}

export const dashboardSettings: DashboardSettings = {
  status: (brainId) => call("dashboard_status", { brainId }),
  urlSet: (brainId, url) => call("dashboard_url_set", { brainId, url }),
  passwordSet: (brainId, value) => call("dashboard_password_set", { brainId, value }),
  passwordClear: (brainId) => call("dashboard_password_clear", { brainId }),
};

/** The real `DashboardSource`: the cached reads, the refresh and one list page. */
export const dashboardSource: DashboardSource = {
  get: (brainId): Promise<DashboardSnapshot> => call("dashboard_get", { brainId }),
  refresh: (brainId): Promise<DashboardSnapshot> => call("dashboard_refresh", { brainId }),
  history: (brainId, metric, days: Days): Promise<DashPoint[]> => call("dashboard_history", { brainId, metric, days }),
  list: (brainId, kind: ListKind, offset: number): Promise<ListPage> => call("dashboard_list", { brainId, kind, offset }),
};
