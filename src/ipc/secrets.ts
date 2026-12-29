import { invoke } from "@tauri-apps/api/core";

/**
 * Write-only secret surface (D-07). A getter must NEVER exist here: secret
 * values live in the OS keychain behind Rust and must not reach the webview.
 * Only set / exists / delete are exposed.
 */

export function setSecret(kind: string, id: string, value: string): Promise<void> {
  return invoke<void>("secret_set", { kind, id, value });
}

export function secretExists(kind: string, id: string): Promise<boolean> {
  return invoke<boolean>("secret_exists", { kind, id });
}

export function deleteSecret(kind: string, id: string): Promise<void> {
  return invoke<void>("secret_delete", { kind, id });
}
