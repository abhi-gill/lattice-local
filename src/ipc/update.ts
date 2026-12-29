import { invoke } from "@tauri-apps/api/core";
import type { UpdateInfo } from "./types";

export function checkForUpdate(): Promise<UpdateInfo | null> {
  return invoke<UpdateInfo | null>("update_check");
}

export function applyUpdate(): Promise<void> {
  return invoke<void>("update_apply");
}
