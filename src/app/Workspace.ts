// Obsidian-shaped Workspace: split -> tabs -> leaves. Events: file-open | active-leaf-change |
// layout-change | link-unresolved. No UI; plans 01-08/01-09 render this model.
import type { EditorView } from "@codemirror/view";
import { Events } from "../model/events";
import { TFile } from "../model/TFile";
import type { Vault } from "../model/Vault";
import type { BufferEntry, BufferStore } from "./BufferStore";

export type ViewMode = "live" | "source" | "reading";

export class MarkdownViewModel {
  readonly file: TFile;
  mode: ViewMode;
  entry: BufferEntry;
  /** Cursor target requested by openFile; the UI consumes and clears it. */
  pendingCursor: { line: number; col: number; len?: number } | null = null;
  /** The editor mounted for THIS leaf (a note shown in two panes has two views over one buffer). */
  editorView: EditorView | null = null;
  /** The edit mode to return to when reading view is toggled off. */
  previousEditMode: "live" | "source" = "live";
  /** Restored selection / scroll fraction; the mounted editor consumes and clears them (never writes). */
  pendingSelection: { anchor: number; head: number } | null = null;
  pendingScroll: number | null = null;
  /** Installed by the mounted editor so layout serialization can read the live cursor and scroll. */
  capture: (() => { selection: { anchor: number; head: number }; scroll: number }) | null = null;
  /** Last captured values, kept after the editor unmounts (tab switch) so they still serialize. */
  lastSelection: { anchor: number; head: number } | null = null;
  lastScroll: number | null = null;

  constructor(file: TFile, entry: BufferEntry, mode: ViewMode = "live") {
    this.file = file;
    this.entry = entry;
    this.mode = mode;
  }

  getViewType(): string {
    return "markdown";
  }
}

export class UnsupportedViewModel {
  readonly file: TFile;
  constructor(file: TFile) {
    this.file = file;
  }

  getViewType(): string {
    return "unsupported";
  }
}

/**
 * A plugin-hosted view (Pattern 5, 05-12). `leaf.view` IS this instance so plugin `instanceof`
 * checks (`n.view instanceof MyView`) pass. Implemented by the obsidian-shim `ItemView`/`TextFileView`
 * classes; the model only needs its view type and (optional) backing file.
 */
export interface HostedView {
  getViewType(): string;
  readonly file: TFile | null;
}

/** Builds a hosted view for a leaf; `file` is the opened file, or null for fileless sidebar views. */
export type HostedViewFactory = (leaf: WorkspaceLeaf, file: TFile | null) => HostedView;

export type ViewModel = MarkdownViewModel | UnsupportedViewModel | HostedView;

/** A restored tab whose buffer is not loaded yet (loaded when the tab becomes active). */
export interface DeferredLeaf {
  file: TFile;
  mode: ViewMode;
  selection?: { anchor: number; head: number };
  scroll?: number;
}

/** The state a plugin passes to `leaf.setViewState(...)` (the subset Lattice honours). */
export interface LeafViewState {
  type: string;
  active?: boolean;
  state?: Record<string, unknown>;
}

export class WorkspaceLeaf {
  readonly id: string;
  view: ViewModel | null = null;
  deferred: DeferredLeaf | null = null;
  /** Back-reference so setViewState/loadIfDeferred can reach the view registry (set by Workspace). */
  workspace: Workspace | null = null;
  /** The App facade a hosted view reads as `this.app` (populated by the plugin workspace facade). */
  app: unknown = null;

  constructor(id: string) {
    this.id = id;
  }

  get file(): TFile | null {
    return this.view?.file ?? this.deferred?.file ?? null;
  }

  /** True while this leaf is a restored placeholder whose buffer/view is not materialised yet. */
  get isDeferred(): boolean {
    return this.deferred !== null && this.view === null;
  }

  /** Obsidian `leaf.setViewState`: instantiate a registered plugin view of `state.type` in this leaf. */
  async setViewState(state: LeafViewState): Promise<void> {
    await this.workspace?.applyViewState(this, state);
  }

  /** Obsidian `leaf.loadIfDeferred`: load a restored tab's buffer/view immediately (resolves now). */
  async loadIfDeferred(): Promise<void> {
    if (this.deferred && !this.view) await this.workspace?.materialize(this);
  }

  getViewState(): { type: string; path: string | null; mode: ViewMode | null } {
    const v = this.view;
    if (!v) {
      const d = this.deferred;
      if (!d) return { type: "empty", path: null, mode: null };
      const md = d.file.extension === "md";
      return { type: md ? "markdown" : "unsupported", path: d.file.path, mode: md ? d.mode : null };
    }
    return { type: v.getViewType(), path: v.file?.path ?? null, mode: v instanceof MarkdownViewModel ? v.mode : null };
  }
}

export class WorkspaceTabs {
  children: WorkspaceLeaf[] = [];
  activeIndex = -1;
}

export type SplitDirection = "vertical" | "horizontal";
export type LayoutNode = WorkspaceSplit | WorkspaceTabs;

/** Deepest allowed nesting of splits (the root counts as 1). */
export const MAX_SPLIT_DEPTH = 4;

const equalSizes = (n: number): number[] => Array.from({ length: n }, () => 1 / n);

/**
 * "vertical" lays children out side by side (a vertical divider, Obsidian's "split right");
 * "horizontal" stacks them (a horizontal divider, "split down"). `sizes` are fractions summing to 1.
 */
export class WorkspaceSplit {
  direction: SplitDirection;
  children: LayoutNode[];
  sizes: number[];

  constructor(direction: SplitDirection, children: LayoutNode[], sizes?: number[]) {
    this.direction = direction;
    this.children = children;
    this.sizes = sizes && sizes.length === children.length ? sizes : equalSizes(children.length);
  }
}

export interface LeafSpec {
  id?: string;
  file: TFile;
  mode: ViewMode;
  selection?: { anchor: number; head: number };
  scroll?: number;
}

/** A validated, file-resolved layout tree ready to install (built by layout-persistence). */
export type TreeSpec =
  | { kind: "tabs"; activeIndex: number; leaves: LeafSpec[] }
  | { kind: "split"; direction: SplitDirection; sizes: number[]; children: TreeSpec[] };

export interface OpenFileOptions {
  newLeaf?: boolean | "tab";
  active?: boolean;
  line?: number;
  col?: number;
  /** With `line`/`col`: select this many UTF-16 units instead of placing a caret (search results). */
  len?: number;
  mode?: ViewMode;
}

export interface WorkspaceLayout {
  version: 1;
  leaves: { path: string; mode: ViewMode }[];
  activeIndex: number;
}

export type LinkResolver = (linktext: string, sourcePath: string) => TFile | null;

const MAX_RECENT = 20;

export class Workspace extends Events {
  readonly vault: Vault;
  readonly buffers: BufferStore;
  readonly rootSplit: WorkspaceSplit;
  /** Tab-based right sidebar (Lattice renders it as Svelte tabs); a plugin ItemView becomes a tab. */
  readonly rightSidebar: WorkspaceTabs = new WorkspaceTabs();
  activeTabs: WorkspaceTabs;
  activeLeaf: WorkspaceLeaf | null = null;
  layoutReady = false;
  linkResolver: LinkResolver;

  /** type -> factory (plugin view registry, 05-12). */
  private viewFactories = new Map<string, HostedViewFactory>();
  /** file extension (no dot) -> view type, so openFile routes by registered extension. */
  private extensionViews = new Map<string, string>();

  private nextId = 1;
  private recent: string[] = [];
  private readyCallbacks: (() => void)[] = [];

  constructor(vault: Vault, buffers: BufferStore) {
    super();
    this.vault = vault;
    this.buffers = buffers;
    this.activeTabs = new WorkspaceTabs();
    this.rootSplit = new WorkspaceSplit("vertical", [this.activeTabs], [1]);
    this.linkResolver = (lt) => this.defaultResolve(lt);

    buffers.setReferenceCheck((path) => this.getLeaves().some((l) => l.file?.path === path));

    // TFile objects are re-pathed in place by the Vault; keep derived indexes in sync.
    vault.on("rename", (file: TFile | { path: string }, oldPath: string) => {
      if (!(file instanceof TFile)) return;
      buffers.rekey(oldPath, file.path);
      this.recent = this.recent.map((p) => (p === oldPath ? file.path : p));
      this.trigger("layout-change");
    });
    vault.on("delete", (file: TFile | { path: string }) => {
      this.recent = this.recent.filter((p) => p !== file.path);
    });
    // Open leaves are kept on delete so unsaved text can still be saved as a copy.
    vault.on("modify", (file: TFile | { path: string }) => {
      const entry = buffers.peek(file.path);
      if (entry) void entry.save.onExternalChange().catch(() => undefined);
    });
  }

  // ---- tree queries ----------------------------------------------------

  getLeaves(): WorkspaceLeaf[] {
    const out: WorkspaceLeaf[] = [];
    const walk = (n: WorkspaceSplit | WorkspaceTabs) => {
      if (n instanceof WorkspaceTabs) out.push(...n.children);
      else n.children.forEach(walk);
    };
    walk(this.rootSplit);
    return out;
  }

  /** Main-area leaves plus right-sidebar leaves (plugin views may live in either, 05-12). */
  getAllLeaves(): WorkspaceLeaf[] {
    return [...this.getLeaves(), ...this.rightSidebar.children];
  }

  getLeavesOfType(type: string): WorkspaceLeaf[] {
    return this.getAllLeaves().filter((l) => l.view?.getViewType() === type);
  }

  /** Visit every leaf (main + sidebar). Obsidian `iterateAllLeaves`. */
  iterateAllLeaves(callback: (leaf: WorkspaceLeaf) => void): void {
    for (const leaf of this.getAllLeaves()) callback(leaf);
  }

  // ---- plugin view registry (05-12, Pattern 5) -------------------------

  /** Register a factory that builds a hosted view of `type`. Returns a disposer (Pattern 4 unload). */
  registerViewFactory(type: string, factory: HostedViewFactory): () => void {
    this.viewFactories.set(type, factory);
    return () => {
      if (this.viewFactories.get(type) === factory) this.viewFactories.delete(type);
    };
  }

  /** Route files with `extension` (no leading dot) to the plugin view `type` in openFile. */
  registerExtensionView(extension: string, type: string): () => void {
    const prev = this.extensionViews.get(extension);
    this.extensionViews.set(extension, type);
    return () => {
      if (this.extensionViews.get(extension) !== type) return;
      if (prev) this.extensionViews.set(extension, prev);
      else this.extensionViews.delete(extension);
    };
  }

  hasViewType(type: string): boolean {
    return this.viewFactories.has(type);
  }

  private createHostedView(type: string | undefined, leaf: WorkspaceLeaf, file: TFile | null): HostedView | null {
    if (!type) return null;
    return this.viewFactories.get(type)?.(leaf, file) ?? null;
  }

  /** Instantiate a registered plugin view in `leaf` (Obsidian `leaf.setViewState`). */
  async applyViewState(leaf: WorkspaceLeaf, state: LeafViewState): Promise<void> {
    const view = this.createHostedView(state.type, leaf, leaf.file ?? null);
    if (!view) return;
    leaf.view = view;
    leaf.deferred = null;
    this.trigger("layout-change");
    if (state.active !== false) {
      if (this.rightSidebar.children.includes(leaf)) this.revealLeaf(leaf);
      else this.activate(leaf, true);
    }
  }

  // ---- right sidebar (05-12) -------------------------------------------

  /** Obsidian `getRightLeaf(false)`: reuse an empty sidebar leaf, or create one (split adds a new one). */
  getRightLeaf(split: boolean): WorkspaceLeaf {
    if (!split) {
      const empty = this.rightSidebar.children.find((l) => !l.view && !l.deferred);
      if (empty) return empty;
    }
    const leaf = this.newLeaf();
    this.rightSidebar.children.push(leaf);
    if (this.rightSidebar.activeIndex < 0) this.rightSidebar.activeIndex = 0;
    return leaf;
  }

  /** Obsidian `revealLeaf`: focus a leaf — a sidebar tab becomes the active sidebar tab. */
  revealLeaf(leaf: WorkspaceLeaf): void {
    const si = this.rightSidebar.children.indexOf(leaf);
    if (si >= 0) {
      this.rightSidebar.activeIndex = si;
      this.trigger("layout-change");
      return;
    }
    this.activate(leaf, true);
  }

  getActiveFile(): TFile | null {
    return this.activeLeaf?.file ?? null;
  }

  getActiveViewOfType<T extends ViewModel>(type: abstract new (...args: never[]) => T): T | null {
    const v = this.activeLeaf?.view;
    return v instanceof type ? (v as T) : null;
  }

  onLayoutReady(cb: () => void): void {
    if (this.layoutReady) cb();
    else this.readyCallbacks.push(cb);
  }

  setLayoutReady(): void {
    if (this.layoutReady) return;
    this.layoutReady = true;
    const cbs = this.readyCallbacks;
    this.readyCallbacks = [];
    cbs.forEach((cb) => cb());
  }

  // ---- leaves ----------------------------------------------------------

  /** Single construction point so every leaf carries its workspace back-reference (05-12). */
  private newLeaf(id?: string): WorkspaceLeaf {
    const leaf = new WorkspaceLeaf(id ?? `leaf-${this.nextId++}`);
    leaf.workspace = this;
    return leaf;
  }

  private createLeaf(): WorkspaceLeaf {
    const leaf = this.newLeaf();
    const tabs = this.activeTabs;
    const at = tabs.activeIndex >= 0 ? tabs.activeIndex + 1 : tabs.children.length;
    tabs.children.splice(at, 0, leaf);
    if (tabs.activeIndex < 0) tabs.activeIndex = 0;
    return leaf;
  }

  getLeaf(newLeaf: boolean | "tab" = false): WorkspaceLeaf {
    if (!newLeaf && this.activeLeaf) return this.activeLeaf;
    if (!newLeaf) {
      const first = this.getLeaves()[0];
      if (first) return first;
    }
    return this.createLeaf();
  }

  setActiveLeaf(leaf: WorkspaceLeaf): void {
    this.activate(leaf, false);
  }

  private findTabs(leaf: WorkspaceLeaf): WorkspaceTabs | null {
    let found: WorkspaceTabs | null = null;
    const walk = (n: WorkspaceSplit | WorkspaceTabs) => {
      if (n instanceof WorkspaceTabs) {
        if (n.children.includes(leaf)) found = n;
      } else n.children.forEach(walk);
    };
    walk(this.rootSplit);
    return found;
  }

  private activate(leaf: WorkspaceLeaf, force: boolean): void {
    const tabs = this.findTabs(leaf);
    if (!tabs) return;
    const changed = this.activeLeaf !== leaf;
    this.activeTabs = tabs;
    tabs.activeIndex = tabs.children.indexOf(leaf);
    this.activeLeaf = leaf;
    if (leaf.file) this.touchRecent(leaf.file.path);
    if (leaf.deferred && !leaf.view) void this.materialize(leaf);
    if (changed || force) this.trigger("active-leaf-change", leaf);
  }

  /** Load the buffer of a restored (deferred) tab. */
  async materialize(leaf: WorkspaceLeaf): Promise<void> {
    const d = leaf.deferred;
    if (!d || leaf.view) return;
    let view: ViewModel;
    try {
      if (d.file.extension === "md") {
        const md = new MarkdownViewModel(d.file, await this.buffers.get(d.file), d.mode);
        md.pendingSelection = d.selection ?? null;
        md.pendingScroll = d.scroll ?? null;
        view = md;
      } else {
        view = this.createHostedView(this.extensionViews.get(d.file.extension), leaf, d.file) ?? new UnsupportedViewModel(d.file);
      }
    } catch {
      return; // unreadable now: stays a placeholder tab
    }
    if (leaf.deferred !== d || leaf.view) return;
    if (!this.findTabs(leaf)) {
      this.buffers.release(d.file.path); // closed while loading
      return;
    }
    leaf.view = view;
    leaf.deferred = null;
    this.trigger("layout-change");
  }

  private touchRecent(path: string): void {
    this.recent = [path, ...this.recent.filter((p) => p !== path)].slice(0, MAX_RECENT);
  }

  getRecentFiles(n = MAX_RECENT): string[] {
    return this.recent.slice(0, Math.min(n, MAX_RECENT));
  }

  // ---- open / close ----------------------------------------------------

  async openFile(file: TFile, opts: OpenFileOptions = {}): Promise<WorkspaceLeaf> {
    const wantNew = opts.newLeaf === true || opts.newLeaf === "tab";
    const active = opts.active !== false;

    if (!wantNew) {
      const existing = this.getLeaves().find((l) => l.file === file);
      if (existing) {
        if (opts.line !== undefined && existing.view instanceof MarkdownViewModel) {
          existing.view.pendingCursor = { line: opts.line, col: opts.col ?? 0, ...(opts.len ? { len: opts.len } : {}) };
        }
        if (active) this.activate(existing, true);
        this.trigger("file-open", file);
        this.trigger("layout-change");
        return existing;
      }
    }

    const leaf = this.getLeaf(wantNew);
    const previous = leaf.file;
    let view: ViewModel;
    if (file.extension === "md") {
      const entry = await this.buffers.get(file);
      const md = new MarkdownViewModel(file, entry, opts.mode ?? "live");
      if (opts.line !== undefined) md.pendingCursor = { line: opts.line, col: opts.col ?? 0, ...(opts.len ? { len: opts.len } : {}) };
      view = md;
    } else {
      view = this.createHostedView(this.extensionViews.get(file.extension), leaf, file) ?? new UnsupportedViewModel(file);
    }
    leaf.view = view;
    leaf.deferred = null;
    if (previous && previous !== file) await this.releaseIfUnused(previous);
    if (active) this.activate(leaf, true);
    else if (!this.activeLeaf) this.activate(leaf, true);
    this.trigger("layout-change");
    this.trigger("file-open", file);
    return leaf;
  }

  /** Flush then drop the buffer when no leaf shows the file any more (T-01-24). */
  private async releaseIfUnused(file: TFile): Promise<void> {
    if (this.getLeaves().some((l) => l.file === file)) return;
    const entry = this.buffers.peek(file.path);
    if (!entry) return;
    await entry.save.flush();
    this.buffers.release(file.path);
  }

  async closeLeaf(leaf: WorkspaceLeaf): Promise<void> {
    const tabs = this.findTabs(leaf);
    if (!tabs) return;
    const file = leaf.file;
    const idx = tabs.children.indexOf(leaf);
    const wasActive = this.activeLeaf === leaf;

    // Flush BEFORE the buffer can be released, and before the leaf disappears from the tree.
    const shownElsewhere = file ? this.getLeaves().some((l) => l !== leaf && l.file === file) : true;
    if (file && !shownElsewhere) {
      const entry = this.buffers.peek(file.path);
      if (entry) await entry.save.flush();
    }

    tabs.children.splice(idx, 1);
    if (file && !shownElsewhere) this.buffers.release(file.path);

    if (tabs.children.length === 0) {
      tabs.activeIndex = -1;
      const neighbor = this.removeEmptyTabs(tabs);
      if (neighbor) {
        if (wasActive || !this.activeLeaf) {
          this.activeLeaf = null;
          const next = neighbor.children[Math.max(0, neighbor.activeIndex)];
          if (next) this.activate(next, true);
        }
      } else if (wasActive) {
        this.activeLeaf = null;
        this.trigger("active-leaf-change", null);
      }
    } else if (wasActive) {
      const next = tabs.children[Math.max(0, idx - 1)] as WorkspaceLeaf;
      this.activeLeaf = null;
      this.activate(next, true);
    } else {
      tabs.activeIndex = this.activeLeaf ? tabs.children.indexOf(this.activeLeaf) : tabs.activeIndex;
    }
    this.trigger("layout-change");
  }

  // ---- splits ------------------------------------------------------------

  private parentOf(node: LayoutNode): WorkspaceSplit | null {
    let found: WorkspaceSplit | null = null;
    const walk = (n: LayoutNode) => {
      if (n instanceof WorkspaceSplit) {
        if (n.children.includes(node)) found = n;
        n.children.forEach(walk);
      }
    };
    walk(this.rootSplit);
    return found;
  }

  /** Number of splits from the root down to and including `split`. */
  private splitDepth(split: WorkspaceSplit): number {
    let d = 1;
    for (let p = this.parentOf(split); p; p = this.parentOf(p)) d++;
    return d;
  }

  getTabGroups(): WorkspaceTabs[] {
    const out: WorkspaceTabs[] = [];
    const walk = (n: LayoutNode) => {
      if (n instanceof WorkspaceTabs) out.push(n);
      else n.children.forEach(walk);
    };
    walk(this.rootSplit);
    return out;
  }

  /**
   * Split the pane holding `leaf`: a sibling tabs group opens the same file and becomes active.
   * Returns null when the nesting limit (MAX_SPLIT_DEPTH) would be exceeded or the leaf is unknown.
   */
  splitLeaf(leaf: WorkspaceLeaf, direction: SplitDirection): WorkspaceLeaf | null {
    const tabs = this.findTabs(leaf);
    const parent = tabs ? this.parentOf(tabs) : null;
    if (!tabs || !parent) return null;
    const idx = parent.children.indexOf(tabs);
    const sameAxis = parent.direction === direction || parent.children.length === 1;
    if (!sameAxis && this.splitDepth(parent) + 1 > MAX_SPLIT_DEPTH) return null;

    const newTabs = new WorkspaceTabs();
    const nl = this.newLeaf();
    newTabs.children = [nl];
    newTabs.activeIndex = 0;
    const v = leaf.view;
    if (v instanceof MarkdownViewModel) {
      const copy = new MarkdownViewModel(v.file, v.entry, v.mode);
      copy.previousEditMode = v.previousEditMode;
      nl.view = copy;
    } else if (v instanceof UnsupportedViewModel) nl.view = new UnsupportedViewModel(v.file);
    else if (leaf.deferred) nl.deferred = { ...leaf.deferred };

    if (sameAxis) {
      parent.direction = direction;
      const half = (parent.sizes[idx] ?? 1) / 2;
      parent.sizes[idx] = half;
      parent.children.splice(idx + 1, 0, newTabs);
      parent.sizes.splice(idx + 1, 0, half);
    } else {
      parent.children[idx] = new WorkspaceSplit(direction, [tabs, newTabs]);
    }
    this.activate(nl, true);
    this.trigger("layout-change");
    return nl;
  }

  /** Drop an empty tabs group and collapse single-child splits. Returns a surviving neighbour, or null if it is the last group. */
  private removeEmptyTabs(tabs: WorkspaceTabs): WorkspaceTabs | null {
    if (this.getTabGroups().length <= 1) return null;
    const parent = this.parentOf(tabs);
    if (!parent) return null;
    const idx = parent.children.indexOf(tabs);
    const gone = parent.sizes[idx] ?? 0;
    parent.children.splice(idx, 1);
    parent.sizes.splice(idx, 1);
    const rest = 1 - gone;
    parent.sizes = rest > 1e-6 ? parent.sizes.map((x) => x / rest) : equalSizes(parent.children.length);
    const near = parent.children[Math.max(0, idx - 1)] as LayoutNode;
    let neighbor: LayoutNode = near;
    while (neighbor instanceof WorkspaceSplit) neighbor = neighbor.children[0] as LayoutNode;
    this.collapse(parent);
    if (!(this.activeTabs && this.getTabGroups().includes(this.activeTabs))) this.activeTabs = neighbor as WorkspaceTabs;
    return neighbor as WorkspaceTabs;
  }

  private collapse(split: WorkspaceSplit): void {
    if (split.children.length !== 1) return;
    const only = split.children[0] as LayoutNode;
    if (split === this.rootSplit) {
      if (only instanceof WorkspaceSplit) {
        split.direction = only.direction;
        split.children = only.children;
        split.sizes = only.sizes;
      }
      return;
    }
    const grand = this.parentOf(split);
    if (!grand) return;
    const gi = grand.children.indexOf(split);
    const slot = grand.sizes[gi] ?? 1 / grand.children.length;
    if (only instanceof WorkspaceSplit && only.direction === grand.direction) {
      grand.children.splice(gi, 1, ...only.children);
      grand.sizes.splice(gi, 1, ...only.sizes.map((x) => x * slot));
    } else {
      grand.children[gi] = only;
    }
    this.collapse(grand);
  }

  /** Update a split's divider position (fractions); called by the divider drag. */
  setSplitSizes(split: WorkspaceSplit, sizes: number[]): void {
    if (sizes.length !== split.children.length) return;
    split.sizes = sizes;
    this.trigger("layout-change");
  }

  /** Replace the whole layout with a validated tree. Only each pane's visible tab loads its buffer now. */
  async installTree(spec: TreeSpec, activeLeafId?: string | null): Promise<void> {
    for (const leaf of [...this.getLeaves()]) await this.closeLeaf(leaf);
    const byId = new Map<string, WorkspaceLeaf>();
    const visible: WorkspaceLeaf[] = [];
    const build = (n: TreeSpec): LayoutNode => {
      if (n.kind === "tabs") {
        const tabs = new WorkspaceTabs();
        for (const l of n.leaves) {
          const leaf = this.newLeaf();
          leaf.deferred = { file: l.file, mode: l.mode, selection: l.selection, scroll: l.scroll };
          tabs.children.push(leaf);
          if (l.id) byId.set(l.id, leaf);
        }
        tabs.activeIndex = tabs.children.length ? Math.min(Math.max(0, n.activeIndex), tabs.children.length - 1) : -1;
        const shown = tabs.children[tabs.activeIndex];
        if (shown) visible.push(shown);
        return tabs;
      }
      return new WorkspaceSplit(n.direction, n.children.map(build), n.sizes);
    };
    const built = build(spec);
    if (built instanceof WorkspaceTabs) {
      this.rootSplit.children = [built];
      this.rootSplit.sizes = [1];
    } else {
      this.rootSplit.direction = built.direction;
      this.rootSplit.children = built.children;
      this.rootSplit.sizes = built.sizes;
    }
    const groups = this.getTabGroups();
    this.activeTabs = groups[0] ?? new WorkspaceTabs();
    this.activeLeaf = null;
    await Promise.all(visible.map((l) => this.materialize(l)));
    const target = (activeLeafId ? byId.get(activeLeafId) : undefined) ?? visible[0] ?? null;
    if (target) this.activate(target, true);
    this.trigger("layout-change");
    this.setLayoutReady();
  }

  // ---- links -----------------------------------------------------------

  private defaultResolve(linktext: string): TFile | null {
    const target = linktext.trim();
    if (!target) return null;
    const exact = this.vault.getFileByPath(target) ?? this.vault.getFileByPath(`${target}.md`);
    if (exact) return exact;
    const lower = target.toLowerCase().replace(/\.md$/, "");
    const matches = this.vault.getMarkdownFiles().filter((f) => f.basename.toLowerCase() === lower);
    return matches.length === 1 ? (matches[0] as TFile) : null;
  }

  async openLinkText(linktext: string, sourcePath: string, newLeaf?: boolean | "tab"): Promise<void> {
    const cut = linktext.search(/[#|]/);
    const target = cut >= 0 ? linktext.slice(0, cut) : linktext;
    const file = this.linkResolver(target, sourcePath);
    if (!file) {
      this.trigger("link-unresolved", linktext, sourcePath);
      return;
    }
    await this.openFile(file, { newLeaf });
  }

  // ---- layout persistence (minimal single-group form) -------------------

  getLayout(): WorkspaceLayout {
    const leaves: WorkspaceLayout["leaves"] = [];
    let activeIndex = -1;
    for (const leaf of this.getLeaves()) {
      const s = leaf.getViewState();
      if (s.path === null) continue;
      if (leaf === this.activeLeaf) activeIndex = leaves.length;
      leaves.push({ path: s.path, mode: s.mode ?? "live" });
    }
    return { version: 1, leaves, activeIndex };
  }

  async loadLayout(layout: WorkspaceLayout): Promise<void> {
    if (!layout || layout.version !== 1 || !Array.isArray(layout.leaves)) return;
    for (const leaf of [...this.getLeaves()]) await this.closeLeaf(leaf);
    const opened: WorkspaceLeaf[] = [];
    for (const item of layout.leaves) {
      const file = typeof item?.path === "string" ? this.vault.getFileByPath(item.path) : null;
      if (!file) continue;
      const mode: ViewMode = item.mode === "source" || item.mode === "reading" ? item.mode : "live";
      opened.push(await this.openFile(file, { newLeaf: opened.length > 0, active: false, mode }));
    }
    const target = opened[layout.activeIndex] ?? opened[opened.length - 1];
    if (target) this.activate(target, true);
    this.trigger("layout-change");
    this.setLayoutReady();
  }
}
