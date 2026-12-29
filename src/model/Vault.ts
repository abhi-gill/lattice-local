// Obsidian-shaped Vault over an injected VaultBackend. Names/shapes only.
// Events: create | modify | delete | rename. rename passes (file, oldPath).
import type { BackendChangeBatch, BackendNoteRead, BackendTreeEntry, VaultBackend } from "./backend";
import { Events } from "./events";
import { TFile } from "./TFile";
import { TFolder, type TAbstractFile } from "./TFolder";

export { TFile, TFolder };
export type { TAbstractFile };

const ROOT = "/";

/** T-01-23: reject anything that is not a clean vault-relative path. */
export function isValidVaultPath(p: unknown): p is string {
  if (typeof p !== "string" || p.length === 0 || p.startsWith("/") || p.includes("\\")) return false;
  return p.split("/").every((s) => s !== "" && s !== "." && s !== "..");
}

function parentPath(path: string): string {
  const i = path.lastIndexOf("/");
  return i < 0 ? ROOT : path.slice(0, i);
}

export class Vault extends Events {
  private readonly backend: VaultBackend;
  private root = new TFolder(ROOT);
  private byPath = new Map<string, TAbstractFile>();
  private shas = new Map<string, string>();
  private texts = new Map<string, string>();
  private unlisten: (() => void) | null = null;

  constructor(backend: VaultBackend) {
    super();
    this.backend = backend;
    this.byPath.set(ROOT, this.root);
  }

  // ---- lifecycle -------------------------------------------------------

  /** Build the tree from the backend (no events). */
  async load(): Promise<void> {
    this.reconcile(await this.backend.tree(), false);
  }

  /** Load, then follow backend change batches. */
  async start(): Promise<void> {
    await this.load();
    this.unlisten = await this.backend.onChanges((b) => {
      void this.applyChanges(b);
    });
  }

  dispose(): void {
    this.unlisten?.();
    this.unlisten = null;
  }

  // ---- lookup ----------------------------------------------------------

  getRoot(): TFolder {
    return this.root;
  }

  getAbstractFileByPath(path: string): TAbstractFile | null {
    return path === ROOT ? this.root : (this.byPath.get(path) ?? null);
  }

  getFileByPath(path: string): TFile | null {
    const f = this.byPath.get(path);
    return f instanceof TFile ? f : null;
  }

  getFolderByPath(path: string): TFolder | null {
    const f = path === ROOT ? this.root : this.byPath.get(path);
    return f instanceof TFolder ? f : null;
  }

  getFiles(): TFile[] {
    return [...this.byPath.values()].filter((f): f is TFile => f instanceof TFile).sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
  }

  getMarkdownFiles(): TFile[] {
    return this.getFiles().filter((f) => f.extension === "md");
  }

  // ---- reads / writes --------------------------------------------------

  async read(file: TFile): Promise<string> {
    const note = await this.rawRead(file.path);
    this.texts.set(file.path, note.text);
    return note.text;
  }

  async cachedRead(file: TFile): Promise<string> {
    const t = this.texts.get(file.path);
    return t !== undefined ? t : this.read(file);
  }

  /** Last known sha for a path (from read/write/create). */
  shaOf(path: string): string | undefined {
    return this.shas.get(path);
  }

  /**
   * Backend read that records the sha but not the text cache. Used by BufferStore so that the
   * editor buffer, not the vault cache, is the source of truth for open files.
   */
  async rawRead(path: string): Promise<BackendNoteRead> {
    const note = await this.backend.read(path);
    this.shas.set(path, note.sha256);
    this.texts.delete(path);
    return note;
  }

  /** Backend write with an explicit base sha; updates the sha cache, fires no events. */
  async rawWrite(path: string, text: string, baseSha: string): Promise<{ sha256: string; wrote: boolean }> {
    const res = await this.backend.write(path, text, baseSha);
    this.shas.set(path, res.sha256);
    this.texts.delete(path);
    const f = this.getFileByPath(path);
    if (f && res.wrote) {
      f.stat.size = text.length;
      f.stat.mtime = Date.now();
    }
    return res;
  }

  async modify(file: TFile, data: string): Promise<void> {
    let base = this.shas.get(file.path);
    if (base === undefined) base = (await this.rawRead(file.path)).sha256;
    await this.rawWrite(file.path, data, base);
    this.texts.set(file.path, data);
    this.trigger("modify", file);
  }

  async create(path: string, data: string): Promise<TFile> {
    if (!isValidVaultPath(path)) throw new Error(`invalid path: ${path}`);
    const res = await this.backend.create(path, data);
    this.shas.set(path, res.sha256);
    this.texts.set(path, data);
    const existing = this.getFileByPath(path);
    if (existing) return existing; // watcher echo already added it
    const file = this.addFile(path, { ctime: Date.now(), mtime: Date.now(), size: data.length });
    this.trigger("create", file);
    return file;
  }

  async createFolder(path: string): Promise<TFolder> {
    if (!isValidVaultPath(path)) throw new Error(`invalid path: ${path}`);
    await this.backend.mkdir(path);
    const existing = this.getFolderByPath(path);
    if (existing) return existing;
    const folder = this.ensureFolder(path);
    this.trigger("create", folder);
    return folder;
  }

  /** No link rewriting (L-08): rename only moves the file; link updates are a later, explicit feature. */
  async rename(file: TAbstractFile, newPath: string): Promise<void> {
    if (!isValidVaultPath(newPath)) throw new Error(`invalid path: ${newPath}`);
    const oldPath = file.path;
    await this.backend.rename(oldPath, newPath);
    this.repath(file, newPath);
    this.trigger("rename", file, oldPath);
  }

  async trash(file: TAbstractFile): Promise<void> {
    await this.backend.trash(file.path);
    this.removeEntry(file.path, true);
  }

  /** Same as trash: the backend always sends to the OS trash (never a hard delete). */
  async delete(file: TAbstractFile): Promise<void> {
    return this.trash(file);
  }

  // ---- change batches --------------------------------------------------

  async applyChanges(batch: BackendChangeBatch): Promise<void> {
    if (batch.overflow) {
      this.reconcile(await this.backend.tree(), true);
      return;
    }
    for (const c of batch.changes) {
      if (!isValidVaultPath(c.path)) continue; // T-01-23
      switch (c.kind) {
        case "created":
          this.onCreated(c.path);
          break;
        case "modified": {
          const f = this.getFileByPath(c.path);
          if (!f) {
            this.onCreated(c.path);
          } else {
            f.stat.mtime = Date.now();
            this.trigger("modify", f);
          }
          break;
        }
        case "deleted":
          this.removeEntry(c.path, true);
          break;
        case "renamed": {
          const from = c.from;
          const known = from !== undefined && isValidVaultPath(from) ? this.byPath.get(from) : undefined;
          if (known && !this.byPath.has(c.path)) {
            const oldPath = known.path;
            this.repath(known, c.path);
            this.trigger("rename", known, oldPath);
          } else {
            this.onCreated(c.path);
          }
          break;
        }
        default:
          break; // unknown kinds are ignored
      }
    }
  }

  private onCreated(path: string): void {
    if (this.byPath.has(path)) return; // own operation already applied: no-op
    const now = Date.now();
    const file = this.addFile(path, { ctime: now, mtime: now, size: 0 });
    this.trigger("create", file);
  }

  // ---- tree maintenance ------------------------------------------------

  private ensureFolder(path: string): TFolder {
    if (path === ROOT) return this.root;
    const existing = this.byPath.get(path);
    if (existing instanceof TFolder) return existing;
    const parent = this.ensureFolder(parentPath(path));
    const folder = new TFolder(path);
    folder.parent = parent;
    parent.children.push(folder);
    this.byPath.set(path, folder);
    return folder;
  }

  private addFile(path: string, stat: { ctime: number; mtime: number; size: number }): TFile {
    const parent = this.ensureFolder(parentPath(path));
    const file = new TFile(path, stat);
    file.parent = parent;
    parent.children.push(file);
    this.byPath.set(path, file);
    return file;
  }

  private repath(entry: TAbstractFile, newPath: string): void {
    const oldPath = entry.path;
    if (entry instanceof TFolder) {
      for (const child of [...entry.children]) {
        this.repath(child, newPath + child.path.slice(oldPath.length));
      }
    }
    this.byPath.delete(oldPath);
    const sha = this.shas.get(oldPath);
    if (sha !== undefined) {
      this.shas.delete(oldPath);
      this.shas.set(newPath, sha);
    }
    const text = this.texts.get(oldPath);
    if (text !== undefined) {
      this.texts.delete(oldPath);
      this.texts.set(newPath, text);
    }
    const oldParent = entry.parent;
    entry.setPath(newPath);
    this.byPath.set(newPath, entry);
    const newParent = this.ensureFolder(parentPath(newPath));
    if (oldParent !== newParent) {
      if (oldParent) oldParent.children = oldParent.children.filter((c) => c !== entry);
      entry.parent = newParent;
      newParent.children.push(entry);
    }
  }

  private removeEntry(path: string, emit: boolean): void {
    const entry = this.byPath.get(path);
    if (!entry || entry === this.root) return;
    if (entry instanceof TFolder) {
      for (const child of [...entry.children]) this.removeEntry(child.path, emit);
    }
    this.byPath.delete(path);
    this.shas.delete(path);
    this.texts.delete(path);
    if (entry.parent) entry.parent.children = entry.parent.children.filter((c) => c !== entry);
    if (emit) this.trigger("delete", entry);
  }

  /** Make the model match the backend tree, preserving object identity; optionally fire diffs. */
  private reconcile(entries: BackendTreeEntry[], emit: boolean): void {
    const wanted = new Map<string, BackendTreeEntry>();
    for (const e of entries) if (isValidVaultPath(e.path)) wanted.set(e.path, e);

    for (const [path, entry] of [...this.byPath]) {
      if (entry === this.root) continue;
      const w = wanted.get(path);
      if (!w || w.isDir !== (entry instanceof TFolder)) this.removeEntry(path, emit);
    }
    const sorted = [...wanted.values()].sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
    for (const e of sorted) {
      const existing = this.byPath.get(e.path);
      if (e.isDir) {
        if (!existing) {
          const folder = this.ensureFolder(e.path);
          if (emit) this.trigger("create", folder);
        }
        continue;
      }
      if (existing instanceof TFile) {
        if (existing.stat.mtime !== e.mtimeMs || existing.stat.size !== e.size) {
          existing.stat.mtime = e.mtimeMs;
          existing.stat.size = e.size;
          if (emit) this.trigger("modify", existing);
        }
      } else {
        const file = this.addFile(e.path, { ctime: e.mtimeMs, mtime: e.mtimeMs, size: e.size });
        if (emit) this.trigger("create", file);
      }
    }
  }
}
