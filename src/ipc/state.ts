import { invoke } from "@tauri-apps/api/core";

/** UI state only (never secrets). Keys: ^[a-z0-9][a-z0-9:_.-]{0,95}$, values <= 256 KiB. */
export function getAppState(key: string): Promise<string | null> {
  return invoke<string | null>("app_state_get", { key });
}

export function setAppState(key: string, value: string): Promise<void> {
  return invoke<void>("app_state_set", { key, value });
}
