// Raw `DataAdapter` surface over the `plugin_fs` broker (D-04/D-07, PLGN-06).
//
// Obsidian's `vault.adapter` is the escape hatch plugins use for raw, vault-relative path I/O
// (including dot-dirs and binary) that the text+sha `Vault` does not cover. Every effect here is
// brokered by `plugin_fs`, authenticated by the Rust-minted per-activation TOKEN (D-05) — never a
// JS-supplied id, never `@tauri-apps/*` directly (that import is lint-banned in this zone, D-04).
//
// Only the ops already present in the register-once `plugin_fs` surface (05-04) are wired:
// exists/read/write/mkdir/remove/rename/list. The rest (append/stat/rmdir/copy + binary read/write)
// are LOUD stubs — they throw `UnsupportedApiError` rather than silently returning a wrong shape
// (Pitfall 3 / D-01). Their Rust backing lands with the `plugin_fs` broker buildout (05-07); this
// file is the handoff point for 05-12/05-14.
//
// `list` (05-17): icon-folder scans its own `.obsidian/icons` dir for icon-pack FOLDERS at load, so
// `list` is wired over the `plugin_fs` `list` op. The broker reports flat vault-relative `entries`;
// Obsidian's `ListedFiles` wants a `{files, folders}` split, so entries are split by the broker's
// directory convention (a trailing `/` marks a folder). Entries with no marker are treated as FILES
// — the conservative choice (icon-folder reads `.folders` for packs, so an unmarked entry is simply
// not loaded as a pack; never a wrong, icon-injecting guess). For an empty icons dir (fresh vault)
// this is trivially `{files:[], folders:[]}` and icon-folder proceeds with no packs.
import { pluginFs } from "../../ipc/plugins";
import { UnsupportedApiError } from "./unsupported";

/** Obsidian's `DataAdapter.list` result: the vault-relative file and folder paths under a dir. */
export interface ListedFiles {
  files: string[];
  folders: string[];
}

export interface AdapterConfig {
  /** Rust-minted per-activation token — the only identity the broker trusts (D-05). */
  token: string;
  /** Absolute vault base path from `plugin_activate` (D-05); used for the sync getBasePath/getFullPath. */
  basePath: string;
}

/** Normalise a vault-relative path for joining (drop leading/trailing slashes). */
function rel(path: string): string {
  return path.replace(/^\/+/, "").replace(/\/+$/, "");
}

function basename(path: string): string {
  const trimmed = path.replace(/\/+$/, "");
  const i = trimmed.lastIndexOf("/");
  return i < 0 ? trimmed : trimmed.slice(i + 1);
}

/**
 * Throw a loud, explicit "not yet brokered" error for an adapter op. `args` is accepted so a
 * caller's arguments are consumed (never silently dropped) and the handoff stays explicit.
 */
function notBrokered(member: string, ...args: unknown[]): never {
  void args;
  throw new UnsupportedApiError(
    `vault.adapter.${member}`,
    `vault.adapter.${member} is not yet brokered by Lattice (the plugin_fs backing lands in 05-07).`,
  );
}

export class VaultAdapter {
  private readonly token: string;
  private readonly base: string;

  constructor(cfg: AdapterConfig) {
    this.token = cfg.token;
    this.base = cfg.basePath;
  }

  // ---- sync path helpers (real: derived from the activation base path) ----

  getName(): string {
    return basename(this.base) || "vault";
  }

  getBasePath(): string {
    return this.base;
  }

  getFullPath(normalizedPath: string): string {
    const r = rel(normalizedPath);
    return r === "" ? this.base : `${this.base}/${r}`;
  }

  // ---- brokered async I/O (real: routed through plugin_fs with the token) ----

  async exists(normalizedPath: string): Promise<boolean> {
    const out = await pluginFs(this.token, { op: "exists", path: normalizedPath });
    return out.exists ?? false;
  }

  async read(normalizedPath: string): Promise<string> {
    const out = await pluginFs(this.token, { op: "read", path: normalizedPath });
    return out.contents ?? "";
  }

  async write(normalizedPath: string, data: string): Promise<void> {
    await pluginFs(this.token, { op: "write", path: normalizedPath, contents: data });
  }

  async mkdir(normalizedPath: string): Promise<void> {
    await pluginFs(this.token, { op: "mkdir", path: normalizedPath });
  }

  async remove(normalizedPath: string): Promise<void> {
    await pluginFs(this.token, { op: "remove", path: normalizedPath });
  }

  async rename(normalizedPath: string, normalizedNewPath: string): Promise<void> {
    await pluginFs(this.token, { op: "rename", from: normalizedPath, to: normalizedNewPath });
  }

  // ---- loud stubs (no broker op yet; NOT silent, D-01 / Pitfall 3) ----

  append(normalizedPath: string, data: string): Promise<void> {
    return notBrokered("append", normalizedPath, data);
  }

  stat(normalizedPath: string): Promise<unknown> {
    return notBrokered("stat", normalizedPath);
  }

  async list(normalizedPath: string): Promise<ListedFiles> {
    const out = await pluginFs(this.token, { op: "list", path: normalizedPath });
    const entries = out.entries ?? [];
    const files: string[] = [];
    const folders: string[] = [];
    for (const entry of entries) {
      if (entry.endsWith("/")) folders.push(entry.replace(/\/+$/, ""));
      else files.push(entry);
    }
    return { files, folders };
  }

  rmdir(normalizedPath: string, recursive: boolean): Promise<void> {
    return notBrokered("rmdir", normalizedPath, recursive);
  }

  copy(normalizedPath: string, normalizedNewPath: string): Promise<void> {
    return notBrokered("copy", normalizedPath, normalizedNewPath);
  }

  readBinary(normalizedPath: string): Promise<ArrayBuffer> {
    return notBrokered("readBinary", normalizedPath);
  }

  writeBinary(normalizedPath: string, data: ArrayBuffer): Promise<void> {
    return notBrokered("writeBinary", normalizedPath, data);
  }
}
