// Obsidian `Vault` over the Phase 1 `src/model/Vault` (+ the measured gaps), PLGN-05.
//
// The facade is a THIN adapter: every note-I/O path delegates to the existing model Vault, so
// writes reuse its sha/WriteLog conflict model and watcher-echo suppression (never re-serialising,
// never bypassing WriteLog — T-05-11-2). On top of Phase 1 it adds the surface gaps the four
// curated plugins use (05-RESEARCH gap analysis):
//   - process(file, fn)           — read→transform→modify, reusing the sha conflict model
//   - getName / configDir         — vault identity Obsidian exposes
//   - adapter                     — raw brokered path I/O (adapter.ts, via plugin_fs)
//   - createBinary/modifyBinary/readBinary — LOUD stubs (binary broker I/O lands in 05-07)
//   - processFrontMatter          — declared on fileManager (app.ts); IMPLEMENTED in 05-15
// `on(...)` returns a detachable EventRef so `Component.registerEvent` reverses it on unload.
import type { EventRef as ModelEventRefT } from "../../model/events";
import type { TFile } from "../../model/TFile";
import type { TAbstractFile } from "../../model/TFolder";
import type { Vault } from "../../model/Vault";
import type { VaultAdapter } from "./adapter";
import { detachable, type EventRef } from "./events";
import { UnsupportedApiError } from "./unsupported";

/** Obsidian's default config dir; Lattice mirrors the owner's real `.obsidian` (D-09). */
const DEFAULT_CONFIG_DIR = ".obsidian";

export interface VaultFacadeConfig {
  vault: Vault;
  adapter: VaultAdapter;
  /** Vault display name (Obsidian returns the vault folder name); defaults to the adapter's. */
  name?: string;
  configDir?: string;
}

type VaultEvent = "create" | "modify" | "delete" | "rename";

function notBrokered(member: string, ...args: unknown[]): never {
  void args;
  throw new UnsupportedApiError(
    `vault.${member}`,
    `vault.${member} is not yet supported by Lattice (binary vault I/O lands with the plugin_fs broker, 05-07).`,
  );
}

export class VaultFacade {
  /** Raw path adapter, brokered through plugin_fs (D-07). */
  readonly adapter: VaultAdapter;
  /** Obsidian config dir (`.obsidian`). */
  readonly configDir: string;

  private readonly vault: Vault;
  private readonly name: string;

  constructor(cfg: VaultFacadeConfig) {
    this.vault = cfg.vault;
    this.adapter = cfg.adapter;
    this.configDir = cfg.configDir ?? DEFAULT_CONFIG_DIR;
    this.name = cfg.name ?? cfg.adapter.getName();
  }

  // ---- identity / lookup (pass-through to Phase 1) ----

  getName(): string {
    return this.name;
  }

  getRoot(): ReturnType<Vault["getRoot"]> {
    return this.vault.getRoot();
  }

  getAbstractFileByPath(path: string): TAbstractFile | null {
    return this.vault.getAbstractFileByPath(path);
  }

  getFileByPath(path: string): TFile | null {
    return this.vault.getFileByPath(path);
  }

  getFolderByPath(path: string): ReturnType<Vault["getFolderByPath"]> {
    return this.vault.getFolderByPath(path);
  }

  getFiles(): TFile[] {
    return this.vault.getFiles();
  }

  getMarkdownFiles(): TFile[] {
    return this.vault.getMarkdownFiles();
  }

  // ---- reads / writes (reuse the sha/WriteLog model) ----

  read(file: TFile): Promise<string> {
    return this.vault.read(file);
  }

  cachedRead(file: TFile): Promise<string> {
    return this.vault.cachedRead(file);
  }

  create(path: string, data: string): Promise<TFile> {
    return this.vault.create(path, data);
  }

  createFolder(path: string): ReturnType<Vault["createFolder"]> {
    return this.vault.createFolder(path);
  }

  modify(file: TFile, data: string): Promise<void> {
    return this.vault.modify(file, data);
  }

  /**
   * Obsidian `process`: read the CURRENT contents, transform, write back atomically. Implemented as
   * read→modify so it inherits the model's sha conflict check and WriteLog echo suppression — it
   * never re-serialises and never bypasses WriteLog (T-05-11-2). Returns the written text.
   */
  async process(file: TFile, fn: (data: string) => string): Promise<string> {
    const current = await this.vault.read(file);
    const next = fn(current);
    await this.vault.modify(file, next);
    return next;
  }

  rename(file: TAbstractFile, newPath: string): Promise<void> {
    return this.vault.rename(file, newPath);
  }

  delete(file: TAbstractFile): Promise<void> {
    return this.vault.delete(file);
  }

  /** Obsidian passes a `system` flag; the model always routes to the OS trash (never a hard delete),
   *  so the flag is accepted (plugins pass it at runtime) but has no effect. */
  trash(file: TAbstractFile, ...ignored: unknown[]): Promise<void> {
    void ignored;
    return this.vault.trash(file);
  }

  // ---- events (detachable so registerEvent reverses them) ----

  on(name: VaultEvent, callback: (...args: unknown[]) => unknown, ctx?: unknown): EventRef {
    return detachable(this.vault, this.vault.on(name, callback, ctx));
  }

  offref(ref: EventRef): void {
    this.vault.offref(ref as unknown as ModelEventRefT);
  }

  // ---- gaps whose backing isn't ready: LOUD, never silent (D-01 / Pitfall 3) ----

  createBinary(path: string, data: ArrayBuffer): Promise<TFile> {
    return notBrokered("createBinary", path, data);
  }

  modifyBinary(file: TFile, data: ArrayBuffer): Promise<void> {
    return notBrokered("modifyBinary", file, data);
  }

  readBinary(file: TFile): Promise<ArrayBuffer> {
    return notBrokered("readBinary", file);
  }
}
