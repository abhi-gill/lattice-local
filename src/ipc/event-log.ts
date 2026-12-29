import { invoke } from "@tauri-apps/api/core";

/**
 * The event log (LCC-19): the collector inside Lattice records fleet, agent and brain state changes to weekly JSONL files
 * under the app's data directory (design: docs/design/event-history.md). The webview reads them only through this one
 * read-only command and never sees a path: it names a week, Rust validates it (`YYYY-Www`) and returns that week's text,
 * or null when the file is missing or over the 8 MiB read cap. Parse it with `parseEventLog` (src/agent/events).
 */
export function eventsWeek(week: string): Promise<string | null> {
  return invoke<string | null>("events_week", { week });
}
