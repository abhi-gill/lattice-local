// Test-only mocks for the Phase 1 vault tree/create/mkdir/rename/trash commands.
import { registerMockCommand } from "../mock-ipc";
import { memoryVault } from "./vault-basic";

registerMockCommand("vault_tree", () => memoryVault.tree());
registerMockCommand("vault_create", (a) => memoryVault.create(String(a.path), String(a.text)));
registerMockCommand("vault_mkdir", (a) => memoryVault.mkdir(String(a.path)));
registerMockCommand("vault_rename", (a) => memoryVault.rename(String(a.from), String(a.to)));
registerMockCommand("vault_trash", (a) => memoryVault.trash(String(a.path)));
