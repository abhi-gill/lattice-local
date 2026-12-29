import { invoke } from "@tauri-apps/api/core";
import type { CreateResult, NoteRead, TreeEntry, VaultEntry, VaultInfo, WriteResult } from "./types";

/**
 * Pure pass-through wrappers (D-06): no trim, no newline conversion, no
 * encoding step, no JSON.stringify. The text the editor holds is the file.
 *
 * NoteRead carries eol and bom so the editor can honor them. CM6 normalizes
 * line endings to LF unless EditorState.lineSeparator is configured from
 * NoteRead.eol. Files whose eol is "mixed" or "cr" must open read-only in
 * the editor, since they cannot round-trip through a single line separator.
 */

/** Native folder picker runs in Rust; returns a display path or null. */
export function openVaultDialog(): Promise<string | null> {
  return invoke<string | null>("vault_open_dialog");
}

export function listVault(): Promise<VaultEntry[]> {
  return invoke<VaultEntry[]>("vault_list");
}

export function readNote(path: string): Promise<NoteRead> {
  return invoke<NoteRead>("vault_read", { path });
}

export function writeNote(path: string, text: string, baseSha256: string): Promise<WriteResult> {
  return invoke<WriteResult>("vault_write", { path, text, baseSha256 });
}

export function vaultTree(): Promise<TreeEntry[]> {
  return invoke<TreeEntry[]>("vault_tree");
}

export function createNote(path: string, text: string): Promise<CreateResult> {
  return invoke<CreateResult>("vault_create", { path, text });
}

export function createFolder(path: string): Promise<void> {
  return invoke<void>("vault_mkdir", { path });
}

/** No link rewriting (L-08); no UI in Phase 1. */
export function renameEntry(from: string, to: string): Promise<void> {
  return invoke<void>("vault_rename", { from, to });
}

export function trashEntry(path: string): Promise<void> {
  return invoke<void>("vault_trash", { path });
}

export function vaultInfo(): Promise<VaultInfo> {
  return invoke<VaultInfo>("vault_info");
}

/** Reopens the vault Rust last recorded (no path crosses the boundary); null if gone. */
export function reopenLastVault(): Promise<string | null> {
  return invoke<string | null>("vault_reopen_last");
}
