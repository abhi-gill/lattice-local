// The shapes the Brains dashboard paints from (LCC-30 step 2). They mirror what the Rust cache serializes
// (`brain-client`'s `dash_sync::DashboardSnapshot`): counts, names, states and times only, never page text or a secret.

/** `unavailable` is a route this control center's release lacks; `unread` means no good value was ever read. */
export type SectionState = "ok" | "partial" | "error" | "unavailable" | "unread";

export interface DashSection {
  /** `overview`, `history`, `usage_7|28|90`, or `sec.<name>` for a section of the control center's overview. */
  name: string;
  state: SectionState;
  /** Unix seconds of the last good read. */
  read_at: number | null;
  /** The last good value; null while unread or unavailable (never 0 or {} standing in for it). */
  value: unknown;
  /** Why the newest read failed, shown beside the older good value. */
  error: string | null;
}

export interface DashboardSnapshot {
  /** Unix seconds when the snapshot was taken. */
  now: number;
  sections: DashSection[];
  /** Series names with points, e.g. `health.brain_score`. */
  metrics: string[];
}

export interface DashPoint {
  ts: number;
  value: number;
}

export type ListKind = "pages" | "links" | "timeline" | "tags" | "facts" | "fact_entities";

export interface ListPage {
  kind: ListKind;
  rows: Record<string, string | number | boolean | Array<string | number | boolean>>[];
  offset: number;
  limit: number;
  total: number | null;
  next_offset: number | null;
  brain_wide: boolean;
  db_error: boolean;
}

/** A failed dashboard call: a stable code (`auth_required`, `forbidden`, `not_available`, `server`, `timeout`, ...). */
export interface DashboardError {
  code: string;
  message?: string;
}

/**
 * What the page reads through. The four webview commands the design note names (`brain_dashboard_get`, `_refresh`,
 * `_history`, `_list`) will implement it; they are not added yet (they need a control-center credential, the open
 * A1/A2 decision), so the tests use fixtures.
 */
export interface DashboardSource {
  get(brainId: string): Promise<DashboardSnapshot>;
  refresh(brainId: string): Promise<DashboardSnapshot>;
  history(brainId: string, metric: string, days: 7 | 28 | 90): Promise<DashPoint[]>;
  list(brainId: string, kind: ListKind, offset: number): Promise<ListPage>;
}

export const WINDOWS = [7, 28, 90] as const;
export type Days = (typeof WINDOWS)[number];
export const LIST_KINDS: ListKind[] = ["pages", "links", "timeline", "tags", "facts", "fact_entities"];
