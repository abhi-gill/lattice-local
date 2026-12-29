// Read-only IO seam shared by every agent-dashboard model (type-only Vault import; no node imports).
import type { Vault } from "../model/Vault";

export interface AgentIO {
  /** Resolves file text, or null when the path does not exist. */
  read(path: string): Promise<string | null>;
  /** Vault-relative POSIX paths of every known file. */
  list(): string[];
}

export function memoryIO(files: Record<string, string>): AgentIO {
  return {
    read: async (path) => (Object.prototype.hasOwnProperty.call(files, path) ? files[path] : null),
    list: () => Object.keys(files).sort(),
  };
}

/** Live vault IO. Always rawRead (never the vault text cache, which goes stale on external edits). */
export function vaultIO(vault: Pick<Vault, "rawRead" | "getFiles">): AgentIO {
  return {
    read: async (path) => {
      try {
        return (await vault.rawRead(path)).text;
      } catch {
        return null;
      }
    },
    list: () => vault.getFiles().map((f) => f.path),
  };
}
