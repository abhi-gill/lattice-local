// TS mirror of the Rust vault index with Obsidian's MetadataCache vocabulary. Plain class (not Svelte state).
// Hydrated from a snapshot stream, then patched by seq-numbered deltas; any gap triggers a full resync.
// Events: "changed"(file, data, cache) "deleted"(file, prevCache) "resolve"(file) "resolved"().
//   `data` is always "" (note text is not mirrored).
import type { CachedMetadata } from "../editor/grammar/extract";
import type { CountMap, IndexChanged, IndexChunk, IndexFileEntry } from "../ipc/types";
import { Events } from "./events";
import { TFile } from "./TFile";
import type { Vault } from "./Vault";

/** The injected I/O boundary for the index (implemented over ipc in ipc-backend.ts). */
export interface IndexBackend {
  /** Stream the full index; resolves after the terminal `done` chunk was delivered. */
  snapshot(onChunk: (chunk: IndexChunk) => void): Promise<void>;
  onChanged(handler: (d: IndexChanged) => void): Promise<() => void>;
  onReady(handler: (r: { seq: number }) => void): Promise<() => void>;
}

// ---- link resolution (mirrors fixtures/grammar-golden/SPEC.md h and the Rust resolver) -------------

export interface FileIndex {
  /** lowercase full path -> path */
  full: Map<string, string>;
  /** lowercase note stem -> note paths */
  notes: Map<string, Set<string>>;
  /** lowercase basename (with extension) -> non-note paths */
  others: Map<string, Set<string>>;
}

function isMd(path: string): boolean {
  return path.length > 3 && path.slice(-3).toLowerCase() === ".md";
}

function baseOf(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

function add(map: Map<string, Set<string>>, key: string, path: string): void {
  const set = map.get(key);
  if (set) set.add(path);
  else map.set(key, new Set([path]));
}

export function buildFileIndex(files: Iterable<string>): FileIndex {
  const idx: FileIndex = { full: new Map(), notes: new Map(), others: new Map() };
  for (const p of files) {
    idx.full.set(p.toLowerCase(), p);
    if (isMd(p)) {
      const b = baseOf(p);
      add(idx.notes, b.slice(0, -3).toLowerCase(), p);
    } else {
      add(idx.others, baseOf(p).toLowerCase(), p);
    }
  }
  return idx;
}

/** `#subpath` stripped, trimmed. */
export function linkpathOf(link: string): string {
  const i = link.indexOf("#");
  return (i < 0 ? link : link.slice(0, i)).trim();
}

const asciiLower = (s: string): string => s.replace(/[A-Z]/g, (c) => c.toLowerCase());

function folderParts(path: string): string[] {
  const parts = path.split("/");
  parts.pop();
  return parts;
}

function sharedPrefix(a: string[], b: string[]): number {
  let n = 0;
  while (n < a.length && n < b.length && asciiLower(a[n] as string) === asciiLower(b[n] as string)) n++;
  return n;
}

const cmp = (a: string, b: string): number => (a < b ? -1 : a > b ? 1 : 0);

/** Longest shared leading folder prefix with the source, then shortest path, then lexicographic. */
function closest(cands: Iterable<string>, source: string): string | null {
  const src = folderParts(source);
  let best: string | null = null;
  let bestScore = -1;
  for (const c of cands) {
    const score = sharedPrefix(src, folderParts(c));
    if (best === null) {
      best = c;
      bestScore = score;
      continue;
    }
    const better =
      score !== bestScore
        ? score > bestScore
        : Array.from(c).length !== Array.from(best).length
          ? Array.from(c).length < Array.from(best).length
          : cmp(c, best) < 0;
    if (better) {
      best = c;
      bestScore = score;
    }
  }
  return best;
}

export function resolveIn(idx: FileIndex, linkpath: string, source: string): string | null {
  const lp = linkpathOf(linkpath);
  if (lp === "") return source;
  const l = lp.toLowerCase();
  const exact = idx.full.get(l);
  if (exact !== undefined) return exact;
  if (!l.endsWith(".md")) {
    const withExt = idx.full.get(`${l}.md`);
    if (withExt !== undefined) return withExt;
  }
  if (l.includes("/")) {
    const sfx = [`/${l}`, `/${l}.md`];
    const cands: string[] = [];
    for (const [k, v] of idx.full) if (sfx.some((s) => k.endsWith(s))) cands.push(v);
    return closest(cands, source);
  }
  const noteKey = l.endsWith(".md") ? l.slice(0, -3) : l;
  const notes = idx.notes.get(noteKey);
  if (notes) return closest(notes, source);
  const others = idx.others.get(l);
  if (others) return closest(others, source);
  return null;
}

/** `getFirstLinkpathDest` over a plain path list. */
export function resolveLinkpath(files: string[], linkpath: string, source: string): string | null {
  return resolveIn(buildFileIndex(files), linkpath, source);
}

// ---- the mirror -------------------------------------------------------------------------------------

type Counts = Record<string, number>;

function dict<T>(): Record<string, T> {
  return Object.create(null) as Record<string, T>;
}

function copyCounts(c: CountMap): Counts {
  const out = dict<number>();
  for (const [k, v] of Object.entries(c)) out[k] = v;
  return out;
}

interface Entry {
  mtime: number;
  size: number;
  cache?: CachedMetadata;
}

function tagNames(cache: CachedMetadata | undefined): string[] {
  if (!cache) return [];
  return [...cache.tags.map((t) => t.tag), ...cache.frontmatterTags.map((t) => `#${t}`)];
}

interface Staging {
  files: Map<string, Entry>;
  resolved: Record<string, Counts>;
  unresolved: Record<string, Counts>;
}

export class MetadataCache extends Events {
  private readonly vault: Vault;
  private readonly backend: IndexBackend;
  private entries = new Map<string, Entry>();
  private resolved = dict<Counts>();
  private unresolved = dict<Counts>();
  /** dest -> (source -> count) */
  private backlinksIndex = new Map<string, Map<string, number>>();
  /** lowercase tag -> (path -> [display, count]) */
  private tagIndex = new Map<string, Map<string, { display: string; count: number }>>();
  private fileIndex: FileIndex | null = null;
  private seq = 0;
  private ready = false;
  private hydrating = false;
  private again = false;
  private inflight: Promise<void> | null = null;
  private pending: IndexChanged[] = [];
  private unlisten: (() => void)[] = [];
  private resyncCount = 0;

  constructor(vault: Vault, backend: IndexBackend) {
    super();
    this.vault = vault;
    this.backend = backend;
    const invalidate = (): void => this.invalidateFileIndex();
    vault.on("create", invalidate);
    vault.on("delete", invalidate);
    vault.on("rename", invalidate);
  }

  // ---- lifecycle -----------------------------------------------------------------------------------

  /**
   * Subscribe once to deltas and ready signals, then hydrate (safe to call again on every vault switch: the
   * mirror is cleared first). A failing hydrate (no vault yet) is retried when `index:ready` arrives.
   */
  async start(): Promise<void> {
    this.reset();
    if (this.unlisten.length === 0) {
      this.unlisten.push(await this.backend.onChanged((d) => this.applyDelta(d)));
      this.unlisten.push(await this.backend.onReady(() => void this.hydrate().catch(() => undefined)));
    }
    await this.hydrate().catch(() => undefined);
  }

  /** Forget everything (vault switch). */
  reset(): void {
    this.entries = new Map();
    this.resolved = dict();
    this.unresolved = dict();
    this.backlinksIndex = new Map();
    this.tagIndex = new Map();
    this.seq = 0;
    this.ready = false;
    this.pending = [];
    this.invalidateFileIndex();
  }

  dispose(): void {
    for (const u of this.unlisten) u();
    this.unlisten = [];
  }

  get isReady(): boolean {
    return this.ready;
  }

  /** Last applied seq (test/diagnostic). */
  get currentSeq(): number {
    return this.seq;
  }

  /** How many full resyncs were triggered by gaps (test/diagnostic). */
  get resyncs(): number {
    return this.resyncCount;
  }

  invalidateFileIndex(): void {
    this.fileIndex = null;
  }

  // ---- hydrate / resync ----------------------------------------------------------------------------

  /** Replace all state from a fresh snapshot. Concurrent calls coalesce (one extra pass if requested mid-flight). */
  hydrate(): Promise<void> {
    if (this.inflight) {
      this.again = true;
      return this.inflight;
    }
    const run = async (): Promise<void> => {
      do {
        this.again = false;
        await this.hydrateOnce();
      } while (this.again);
    };
    this.inflight = run().finally(() => {
      this.inflight = null;
    });
    return this.inflight;
  }

  resync(): Promise<void> {
    this.resyncCount++;
    return this.hydrate().catch(() => undefined);
  }

  private async hydrateOnce(): Promise<void> {
    const staging: Staging = { files: new Map(), resolved: dict(), unresolved: dict() };
    let snapshotSeq = 0;
    this.hydrating = true;
    this.pending = [];
    try {
      await this.backend.snapshot((chunk) => {
        if (chunk.kind === "files") {
          for (const f of chunk.files) {
            if (f.cache || isMd(f.path)) staging.files.set(f.path, { mtime: f.mtime, size: f.size, cache: f.cache });
          }
        } else if (chunk.kind === "graph") {
          for (const [k, v] of Object.entries(chunk.resolved)) staging.resolved[k] = copyCounts(v);
          for (const [k, v] of Object.entries(chunk.unresolved)) staging.unresolved[k] = copyCounts(v);
        } else {
          snapshotSeq = chunk.seq;
        }
      });
    } catch (e) {
      this.hydrating = false;
      this.pending = [];
      throw e;
    }
    this.install(staging, snapshotSeq);
    this.hydrating = false;
    const queued = this.pending.filter((d) => d.seq > snapshotSeq).sort((a, b) => a.seq - b.seq);
    this.pending = [];
    for (const d of queued) {
      if (d.seq !== this.seq + 1) {
        this.again = true; // a hole inside the replay: take another snapshot
        break;
      }
      this.apply(d, false);
    }
    this.invalidateFileIndex();
    this.trigger("resolved");
  }

  private install(s: Staging, seq: number): void {
    this.entries = s.files;
    for (const path of this.entries.keys()) {
      s.resolved[path] ??= dict();
      s.unresolved[path] ??= dict();
    }
    this.resolved = s.resolved;
    this.unresolved = s.unresolved;
    this.backlinksIndex = new Map();
    for (const [src, counts] of Object.entries(this.resolved)) this.indexBacklinks(src, undefined, counts);
    this.tagIndex = new Map();
    for (const [path, e] of this.entries) this.indexTags(path, undefined, e.cache);
    this.seq = seq;
    this.ready = true;
  }

  // ---- deltas --------------------------------------------------------------------------------------

  applyDelta(d: IndexChanged): void {
    if (this.hydrating) {
      this.pending.push(d);
      return;
    }
    if (!this.ready) {
      // Nothing to patch yet; the snapshot taken next will include this change.
      void this.hydrate().catch(() => undefined);
      return;
    }
    if (d.seq !== this.seq + 1) {
      void this.resync();
      return;
    }
    this.apply(d, true);
  }

  private apply(d: IndexChanged, fireResolved: boolean): void {
    const deleted: [string, CachedMetadata | undefined][] = [];
    const changed: IndexFileEntry[] = [];
    const touched = new Set<string>();

    for (const path of d.removes) {
      const prev = this.entries.get(path);
      if (!prev) continue;
      this.indexTags(path, prev.cache, undefined);
      this.entries.delete(path);
      this.indexBacklinks(path, this.resolved[path], undefined);
      delete this.resolved[path];
      delete this.unresolved[path];
      deleted.push([path, prev.cache]);
    }
    for (const u of d.upserts) {
      const prev = this.entries.get(u.path);
      this.indexTags(u.path, prev?.cache, u.cache);
      this.entries.set(u.path, { mtime: u.mtime, size: u.size, cache: u.cache });
      changed.push(u);
      touched.add(u.path);
      this.resolved[u.path] ??= dict();
      this.unresolved[u.path] ??= dict();
    }
    for (const [src, counts] of Object.entries(d.resolved)) {
      const old = this.resolved[src];
      if (counts === null) {
        this.indexBacklinks(src, old, undefined);
        delete this.resolved[src];
      } else {
        const next = copyCounts(counts);
        this.indexBacklinks(src, old, next);
        this.resolved[src] = next;
        touched.add(src);
      }
    }
    for (const [src, counts] of Object.entries(d.unresolved)) {
      if (counts === null) delete this.unresolved[src];
      else {
        this.unresolved[src] = copyCounts(counts);
        touched.add(src);
      }
    }
    this.seq = d.seq;
    this.invalidateFileIndex();

    for (const [path, prev] of deleted) this.triggerSafe("deleted", this.fileFor(path), prev ?? null);
    for (const u of changed) this.triggerSafe("changed", this.fileFor(u.path, u), "", u.cache ?? null);
    for (const path of touched) if (this.entries.has(path)) this.triggerSafe("resolve", this.fileFor(path));
    if (fireResolved) this.triggerSafe("resolved");
  }

  private fileFor(path: string, e?: { mtime: number; size: number }): TFile {
    const known = this.vault.getFileByPath(path);
    if (known) return known;
    const entry = e ?? this.entries.get(path);
    return new TFile(path, { ctime: entry?.mtime ?? 0, mtime: entry?.mtime ?? 0, size: entry?.size ?? 0 });
  }

  // ---- derived indexes -----------------------------------------------------------------------------

  private indexBacklinks(src: string, old: Counts | undefined, next: Counts | undefined): void {
    if (old) {
      for (const dest of Object.keys(old)) {
        if (next && dest in next) continue;
        const m = this.backlinksIndex.get(dest);
        if (m) {
          m.delete(src);
          if (m.size === 0) this.backlinksIndex.delete(dest);
        }
      }
    }
    if (next) {
      for (const [dest, n] of Object.entries(next)) {
        let m = this.backlinksIndex.get(dest);
        if (!m) this.backlinksIndex.set(dest, (m = new Map()));
        m.set(src, n);
      }
    }
  }

  private indexTags(path: string, old: CachedMetadata | undefined, next: CachedMetadata | undefined): void {
    for (const name of tagNames(old)) {
      const key = name.toLowerCase();
      const files = this.tagIndex.get(key);
      files?.delete(path);
      if (files && files.size === 0) this.tagIndex.delete(key);
    }
    for (const name of tagNames(next)) {
      const key = name.toLowerCase();
      let files = this.tagIndex.get(key);
      if (!files) this.tagIndex.set(key, (files = new Map()));
      const cur = files.get(path);
      if (cur) cur.count++;
      else files.set(path, { display: name, count: 1 });
    }
  }

  // ---- Obsidian-shaped reads (synchronous) ---------------------------------------------------------

  getFileCache(file: { path: string }): CachedMetadata | null {
    return this.entries.get(file.path)?.cache ?? null;
  }

  getCache(path: string): CachedMetadata | null {
    return this.entries.get(path)?.cache ?? null;
  }

  get resolvedLinks(): Record<string, Record<string, number>> {
    return this.resolved;
  }

  get unresolvedLinks(): Record<string, Record<string, number>> {
    return this.unresolved;
  }

  /** source path -> link count, for notes whose resolved links point at `path`. */
  getBacklinksForPath(path: string): Record<string, number> {
    const out = dict<number>();
    for (const [src, n] of this.backlinksIndex.get(path) ?? []) out[src] = n;
    return out;
  }

  /** `"#tag" -> occurrences`, case-insensitive keys shown in the first-seen (path-sorted) case. */
  getTags(): Record<string, number> {
    const out = dict<number>();
    for (const files of this.tagIndex.values()) {
      let first: string | null = null;
      let display = "";
      let total = 0;
      for (const [p, v] of files) {
        total += v.count;
        if (first === null || p < first) {
          first = p;
          display = v.display;
        }
      }
      out[display] = total;
    }
    return out;
  }

  /** Paths of notes carrying `tag` (with or without leading `#`, any case), sorted. */
  getFilesWithTag(tag: string): string[] {
    const key = (tag.startsWith("#") ? tag : `#${tag}`).toLowerCase();
    return [...(this.tagIndex.get(key)?.keys() ?? [])].sort(cmp);
  }

  private files(): FileIndex {
    this.fileIndex ??= buildFileIndex(this.vault.getFiles().map((f) => f.path));
    return this.fileIndex;
  }

  getFirstLinkpathDest(linkpath: string, sourcePath: string): TFile | null {
    const dest = resolveIn(this.files(), linkpath, sourcePath);
    return dest === null ? null : this.vault.getFileByPath(dest);
  }

  /** Shortest link text that resolves back to `file` from `sourcePath`: basename, then growing path suffixes. */
  fileToLinktext(file: TFile, sourcePath: string, omitMdExtension = true): string {
    const idx = this.files();
    const strip = (p: string): string => (omitMdExtension && isMd(p) ? p.slice(0, -3) : p);
    const parts = file.path.split("/");
    for (let i = parts.length - 1; i >= 0; i--) {
      const candidate = strip(parts.slice(i).join("/"));
      if (resolveIn(idx, candidate, sourcePath) === file.path) return candidate;
    }
    return strip(file.path);
  }
}
