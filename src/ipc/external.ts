import { invoke } from "@tauri-apps/api/core";

/** Open an http/https/mailto link in the system handler. Rust enforces the scheme allowlist. */
export function openExternal(url: string): Promise<void> {
  return invoke<void>("open_external", { url });
}
