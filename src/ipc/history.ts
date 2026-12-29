import { invoke } from "@tauri-apps/api/core";
import type { HistoryEntry } from "./types";

/** Local file-recovery snapshots of `path` for the open vault, newest first (max 200). */
export function listHistory(path: string): Promise<HistoryEntry[]> {
  return invoke<HistoryEntry[]>("history_list", { path });
}

/** Exact text of snapshot `id` (BOM/CRLF preserved); scoped to the open vault by Rust. */
export function readHistory(id: number): Promise<string> {
  return invoke<string>("history_read", { id });
}

/** Snapshot the CURRENT disk content ignoring the 5 minute throttle; true when a row was added. */
export function snapshotNow(path: string): Promise<boolean> {
  return invoke<boolean>("history_snapshot", { path });
}
