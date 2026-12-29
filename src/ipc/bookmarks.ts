import { invoke } from "@tauri-apps/api/core";

/** Raw bookmarks JSON for the open vault from the app-private store (never the vault). `{"items":[]}` when absent. */
export function loadBookmarks(): Promise<string> {
  return invoke<string>("bookmarks_load");
}

/** Replaces the stored bookmarks JSON; Rust validates shape/limits and rejects invalid data. */
export function saveBookmarks(json: string): Promise<void> {
  return invoke<void>("bookmarks_save", { json });
}
