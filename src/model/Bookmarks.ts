// NAV-11 bookmarks model. Persisted in an app-private store (never the vault) as Obsidian-shaped JSON:
// { items: [ { type: "file", title?, path } | { type: "group", title, items } ] }. Unknown fields on
// every object are kept in `raw` and merged back on save, so untouched data round-trips unchanged.
import { Events, type EventRef } from "./events";
import type { TAbstractFile } from "./TFolder";

export interface BookmarkStore {
  load(): Promise<string>;
  save(json: string): Promise<void>;
}

export interface BookmarkNode {
  readonly id: string;
  type: "file" | "group";
  /** Files: optional (display falls back to the file name). Groups: always set. */
  title: string | undefined;
  /** Files only. */
  path?: string;
  /** Groups only. */
  items?: BookmarkNode[];
  /** The parsed JSON object this node came from (unknown fields, key order). */
  raw: Record<string, unknown>;
}

const SAVE_DELAY_MS = 300;
const MAX_DEPTH = 8;
const MAX_ITEMS = 5000;

type VaultLike = { on(name: string, fn: (...a: never[]) => unknown): EventRef; offref(ref: EventRef): void };

const isObj = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === "object" && !Array.isArray(v);

export class Bookmarks extends Events {
  private store: BookmarkStore;
  private delay: number;
  private rootRaw: Record<string, unknown> = {};
  private nodes: BookmarkNode[] = [];
  private seq = 0;
  private loadP: Promise<void> | null = null;
  private loading = false;
  private loaded = false;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private saving: Promise<void> | null = null;
  private dirty = false;
  private refs: EventRef[] = [];
  private vault: VaultLike | null = null;

  constructor(store: BookmarkStore, opts: { delayMs?: number } = {}) {
    super();
    this.store = store;
    this.delay = opts.delayMs ?? SAVE_DELAY_MS;
  }

  // ---- lifecycle -------------------------------------------------------

  /** Follow vault renames/deletes so bookmarks keep pointing at the right files. */
  attach(vault: VaultLike): void {
    this.detach();
    this.vault = vault;
    this.refs = [
      vault.on("rename", ((file: TAbstractFile, oldPath: string) => this.onRename(file.path, oldPath)) as never),
      vault.on("delete", ((file: TAbstractFile) => this.onDelete(file.path)) as never),
    ];
  }

  detach(): void {
    for (const r of this.refs) this.vault?.offref(r);
    this.refs = [];
    this.vault = null;
  }

  /** Idempotent: loads once, concurrent callers share the same load. */
  ensureLoaded(): Promise<void> {
    this.loadP ??= this.load();
    return this.loadP;
  }

  /** Flush a pending save, then load again (used when another vault is opened). */
  async reload(): Promise<void> {
    await this.flush();
    this.loadP = null;
    this.loaded = false;
    return this.ensureLoaded();
  }

  isLoaded(): boolean {
    return this.loaded;
  }

  async load(): Promise<void> {
    this.loading = true;
    try {
      let text: string;
      try {
        text = await this.store.load();
      } catch {
        text = '{"items":[]}';
      }
      this.parse(text);
      this.loaded = true;
    } finally {
      this.loading = false;
    }
    this.trigger("changed");
  }

  /** Clears timers and listeners; a pending save is flushed first. */
  async dispose(): Promise<void> {
    this.detach();
    await this.flush();
  }

  // ---- queries ---------------------------------------------------------

  list(): readonly BookmarkNode[] {
    return this.nodes;
  }

  isBookmarked(path: string): boolean {
    return this.findByPath(path) !== null;
  }

  findById(id: string): BookmarkNode | null {
    return this.walk(this.nodes, (n) => n.id === id)?.node ?? null;
  }

  // ---- mutations -------------------------------------------------------

  add(path: string, opts: { title?: string; groupId?: string | null } = {}): BookmarkNode | null {
    if (!this.loaded || this.findByPath(path)) return null;
    const target = this.groupItems(opts.groupId ?? null);
    if (!target || this.count() >= MAX_ITEMS) return null;
    const node: BookmarkNode = { id: this.nextId(), type: "file", title: opts.title, path, raw: {} };
    target.push(node);
    this.changed();
    return node;
  }

  remove(path: string): boolean {
    const hit = this.findByPath(path);
    if (!hit) return false;
    hit.list.splice(hit.list.indexOf(hit.node), 1);
    this.changed();
    return true;
  }

  removeItem(id: string): boolean {
    const hit = this.walk(this.nodes, (n) => n.id === id);
    if (!hit) return false;
    hit.list.splice(hit.list.indexOf(hit.node), 1);
    this.changed();
    return true;
  }

  /** Returns whether the file is bookmarked after the call. */
  toggle(path: string, opts: { title?: string } = {}): boolean {
    if (this.isBookmarked(path)) {
      this.remove(path);
      return false;
    }
    return this.add(path, opts) !== null;
  }

  addGroup(title: string, parentId: string | null = null): BookmarkNode | null {
    if (!this.loaded) return null;
    const target = this.groupItems(parentId);
    if (!target || this.count() >= MAX_ITEMS) return null;
    if (parentId !== null && this.depthOf(parentId) + 2 > MAX_DEPTH) return null;
    const node: BookmarkNode = { id: this.nextId(), type: "group", title, items: [], raw: {} };
    target.push(node);
    this.changed();
    return node;
  }

  renameItem(id: string, title: string): boolean {
    const n = this.findById(id);
    if (!n) return false;
    const t = title.trim();
    n.title = t === "" && n.type === "file" ? undefined : t;
    this.changed();
    return true;
  }

  /** Moves an item into a group (or to the top level with `null`). Refuses cycles and the depth limit. */
  moveItem(id: string, groupId: string | null): boolean {
    const hit = this.walk(this.nodes, (n) => n.id === id);
    if (!hit) return false;
    const node = hit.node;
    if (groupId !== null) {
      const dest = this.findById(groupId);
      if (!dest || dest.type !== "group") return false;
      if (node.type === "group" && (dest === node || this.walk(node.items ?? [], (n) => n === dest))) return false;
      if (this.depthOf(groupId) + 1 + this.height(node) > MAX_DEPTH) return false;
    }
    const target = this.groupItems(groupId);
    if (!target) return false;
    hit.list.splice(hit.list.indexOf(node), 1);
    target.push(node);
    this.changed();
    return true;
  }

  // ---- vault maintenance -------------------------------------------------

  private onRename(newPath: string, oldPath: string): void {
    let touched = false;
    const visit = (list: BookmarkNode[]) => {
      for (const n of list) {
        if (n.type === "group") visit(n.items ?? []);
        else if (n.path === oldPath) {
          n.path = newPath;
          touched = true;
        } else if (n.path?.startsWith(oldPath + "/")) {
          n.path = newPath + n.path.slice(oldPath.length);
          touched = true;
        }
      }
    };
    visit(this.nodes);
    if (touched) this.changed();
  }

  private onDelete(path: string): void {
    let touched = false;
    const visit = (list: BookmarkNode[]) => {
      for (let i = list.length - 1; i >= 0; i--) {
        const n = list[i];
        if (n.type === "group") visit(n.items ?? []);
        else if (n.path === path || n.path?.startsWith(path + "/")) {
          list.splice(i, 1);
          touched = true;
        }
      }
    };
    visit(this.nodes);
    if (touched) this.changed();
  }

  // ---- persistence -------------------------------------------------------

  /** Canonical JSON text of the current state (unknown fields and key order preserved). */
  serialize(): string {
    const root = this.rootRaw;
    root.items = this.nodes.map((n) => this.toJson(n));
    return JSON.stringify(root);
  }

  private toJson(n: BookmarkNode): Record<string, unknown> {
    const o = n.raw;
    o.type = n.type;
    if (n.type === "file") {
      o.path = n.path;
      if (n.title !== undefined) o.title = n.title;
      else delete o.title;
    } else {
      o.title = n.title ?? "";
      o.items = (n.items ?? []).map((c) => this.toJson(c));
    }
    return o;
  }

  /** Save any pending change now and wait for in-flight saves. */
  async flush(): Promise<void> {
    if (this.timer) {
      clearTimeout(this.timer);
      this.timer = null;
      this.dirty = true;
    }
    for (;;) {
      if (this.saving) {
        await this.saving;
        continue;
      }
      if (!this.dirty || !this.loaded) return;
      await this.runSave();
    }
  }

  private changed(): void {
    this.trigger("changed");
    if (this.loading || !this.loaded) return; // never save during load
    this.dirty = true;
    if (this.timer) clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      this.timer = null;
      void this.kick();
    }, this.delay);
  }

  private async kick(): Promise<void> {
    if (this.saving || !this.dirty) return; // the running save re-kicks when it finishes
    await this.runSave();
  }

  private runSave(): Promise<void> {
    this.dirty = false;
    const json = this.serialize();
    this.saving = this.store
      .save(json)
      .catch(() => {
        this.dirty = true; // keep the change; the next edit or flush retries
      })
      .finally(() => {
        this.saving = null;
        if (this.dirty && !this.timer && this.loaded) this.timer = setTimeout(() => {
          this.timer = null;
          void this.kick();
        }, this.delay);
      });
    return this.saving;
  }

  // ---- internals -----------------------------------------------------------

  private count(list: BookmarkNode[] = this.nodes): number {
    return list.reduce((n, c) => n + 1 + (c.type === "group" ? this.count(c.items ?? []) : 0), 0);
  }

  private nextId(): string {
    return `bm${++this.seq}`;
  }

  private parse(text: string): void {
    let v: unknown;
    try {
      v = JSON.parse(text);
    } catch {
      v = null;
    }
    const root = isObj(v) ? v : {};
    this.rootRaw = root;
    this.nodes = this.parseItems(root.items, 1);
  }

  private parseItems(items: unknown, depth: number): BookmarkNode[] {
    if (!Array.isArray(items) || depth > MAX_DEPTH) return [];
    const out: BookmarkNode[] = [];
    for (const it of items) {
      if (!isObj(it)) continue;
      const title = typeof it.title === "string" ? it.title : undefined;
      if (it.type === "file" && typeof it.path === "string") {
        out.push({ id: this.nextId(), type: "file", title, path: it.path, raw: it });
      } else if (it.type === "group") {
        out.push({ id: this.nextId(), type: "group", title: title ?? "", items: this.parseItems(it.items, depth + 1), raw: it });
      }
    }
    return out;
  }

  private findByPath(path: string): { node: BookmarkNode; list: BookmarkNode[] } | null {
    return this.walk(this.nodes, (n) => n.type === "file" && n.path === path);
  }

  private walk(list: BookmarkNode[], pred: (n: BookmarkNode) => boolean): { node: BookmarkNode; list: BookmarkNode[] } | null {
    for (const n of list) {
      if (pred(n)) return { node: n, list };
      if (n.type === "group") {
        const r = this.walk(n.items ?? [], pred);
        if (r) return r;
      }
    }
    return null;
  }

  private groupItems(groupId: string | null): BookmarkNode[] | null {
    if (groupId === null) return this.nodes;
    const g = this.findById(groupId);
    return g && g.type === "group" ? (g.items ??= []) : null;
  }

  /** Nesting level of a group (top-level group = 1). */
  private depthOf(id: string, list: BookmarkNode[] = this.nodes, d = 1): number {
    for (const n of list) {
      if (n.id === id) return d;
      if (n.type === "group") {
        const r = this.depthOf(id, n.items ?? [], d + 1);
        if (r > 0) return r;
      }
    }
    return 0;
  }

  /** Levels a node adds when placed: files 0, group 1 + deepest child group. */
  private height(n: BookmarkNode): number {
    if (n.type !== "group") return 0;
    return 1 + Math.max(0, ...(n.items ?? []).map((c) => this.height(c)));
  }
}
