// Test-only mock commands for the Phase 0/1 base surface. Later plans add sibling files here.
import { registerMockCommand } from "../mock-ipc";
import { MemoryVault } from "../memory-vault";
import type { VaultEntry, VaultEntryKind } from "../../ipc/types";

export const memoryVault = new MemoryVault();

function kindOf(path: string): VaultEntryKind {
  if (path.endsWith(".md")) return "md";
  if (path.endsWith(".canvas")) return "canvas";
  if (path.endsWith(".base")) return "base";
  return "other";
}

registerMockCommand("app_info", () => ({ name: "Lattice", version: "0.0.0-mock", identifier: "mock.lattice" }));
registerMockCommand("vault_open_dialog", () => "/mock/vault");
registerMockCommand("vault_list", (): VaultEntry[] => memoryVault.paths().map((path) => ({ path, kind: kindOf(path) })));
registerMockCommand("vault_read", (a) => memoryVault.readNote(String(a.path)));
registerMockCommand("vault_write", (a) => memoryVault.write(String(a.path), String(a.text), String(a.baseSha256)));
registerMockCommand("update_check", () => null);
