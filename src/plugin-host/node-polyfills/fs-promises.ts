// `fs/promises` polyfill — async file I/O over the `plugin_fs` broker (05-16, D-05/D-07).
//
// Every method is authenticated by the Rust-minted per-activation TOKEN (D-05) and re-checked in
// Rust against the plugin's grants (deny>allow). The TS side ALSO refuses early when the plugin has
// no fs grant, with a clear message (the dual-gate from 05-RESEARCH §Grant model). The brokered op
// set is exactly what `plugin_fs` supports (05-04/05-07): read/write/list/exists/mkdir/remove/rename.
// Methods with NO broker backing (`stat`/`appendFile`/`copyFile`/`lstat`/`realpath`) throw
// `UnsupportedApiError` naming the call — never a silent wrong shape (Pitfall 3). (The SYNC
// `statSync` that simple-git needs is served separately from the preflight snapshot — see fs.ts.)

import { pluginFs } from "../../ipc/plugins";
import { UnsupportedApiError } from "../obsidian-shim/unsupported";
import { bufferSync } from "./process-buffer";

export interface FsPromisesConfig {
  /** Rust-minted per-activation token — the only identity the broker trusts (D-05). */
  token: string;
  /** True when the plugin holds an fs grant (`fs.vault`/`fs.adapter`); else every call refuses. */
  fsGranted: boolean;
}

/** Strip a leading slash so an absolute path from `path.resolve` becomes vault-relative for the broker. */
function toVaultPath(p: string): string {
  return String(p).replace(/^\/+/, "");
}

type ReadOptions = string | { encoding?: string | null } | null | undefined;

function wantsString(options: ReadOptions): boolean {
  if (typeof options === "string") return true;
  return !!(options && typeof options === "object" && options.encoding);
}

export function createFsPromises(cfg: FsPromisesConfig): Record<string, unknown> {
  const guard = (member: string): void => {
    if (!cfg.fsGranted) {
      throw new UnsupportedApiError(
        `fs/promises.${member}`,
        `fs/promises.${member} refused: this plugin has no filesystem grant. Grant vault filesystem ` +
          `access (native confirmation) to enable it (D-06). The Rust broker re-checks regardless.`,
      );
    }
  };

  const readFile = async (path: string, options?: ReadOptions): Promise<string | Uint8Array> => {
    guard("readFile");
    const out = await pluginFs(cfg.token, { op: "read", path: toVaultPath(path) });
    const text = out.contents ?? "";
    if (wantsString(options)) return text;
    const B = bufferSync();
    return B ? B.from(text, "utf8") : new TextEncoder().encode(text);
  };

  const writeFile = async (path: string, data: string | Uint8Array): Promise<void> => {
    guard("writeFile");
    const contents = typeof data === "string" ? data : new TextDecoder().decode(data);
    await pluginFs(cfg.token, { op: "write", path: toVaultPath(path), contents });
  };

  const readdir = async (path: string, options?: { withFileTypes?: boolean } | string): Promise<string[]> => {
    guard("readdir");
    if (options && typeof options === "object" && options.withFileTypes) {
      throw new UnsupportedApiError(
        "fs/promises.readdir{withFileTypes}",
        "fs/promises.readdir with { withFileTypes: true } is not supported (the plugin_fs list op returns names only).",
      );
    }
    const out = await pluginFs(cfg.token, { op: "list", path: toVaultPath(path) });
    return out.entries ?? [];
  };

  const mkdir = async (path: string): Promise<void> => {
    guard("mkdir");
    await pluginFs(cfg.token, { op: "mkdir", path: toVaultPath(path) });
  };

  const remove = async (path: string): Promise<void> => {
    await pluginFs(cfg.token, { op: "remove", path: toVaultPath(path) });
  };

  const rename = async (from: string, to: string): Promise<void> => {
    guard("rename");
    await pluginFs(cfg.token, { op: "rename", from: toVaultPath(from), to: toVaultPath(to) });
  };

  const access = async (path: string): Promise<void> => {
    guard("access");
    const out = await pluginFs(cfg.token, { op: "exists", path: toVaultPath(path) });
    if (!out.exists) {
      const err = new Error(`ENOENT: no such file or directory, access '${path}'`) as Error & { code?: string };
      err.code = "ENOENT";
      throw err;
    }
  };

  const unsupported = (member: string) => (): never => {
    throw new UnsupportedApiError(
      `fs/promises.${member}`,
      `fs/promises.${member} has no plugin_fs broker backing and is not supported (Pitfall 3). ` +
        `Only read/write/readdir/mkdir/rm/rmdir/unlink/rename/access are brokered.`,
    );
  };

  const mod: Record<string, unknown> = {
    readFile,
    writeFile,
    readdir,
    mkdir,
    rename,
    access,
    // rm/rmdir/unlink all map to the single broker `remove` op (recursive flags are accepted + ignored;
    // the broker removes the named path). guard() runs via the shared remove.
    rm: async (path: string): Promise<void> => {
      guard("rm");
      await remove(path);
    },
    rmdir: async (path: string): Promise<void> => {
      guard("rmdir");
      await remove(path);
    },
    unlink: async (path: string): Promise<void> => {
      guard("unlink");
      await remove(path);
    },
    // No broker backing — loud, named refusals (never a silent wrong stat/append/copy).
    stat: unsupported("stat"),
    lstat: unsupported("lstat"),
    appendFile: unsupported("appendFile"),
    copyFile: unsupported("copyFile"),
    realpath: unsupported("realpath"),
  };
  mod.default = mod;
  return mod;
}
