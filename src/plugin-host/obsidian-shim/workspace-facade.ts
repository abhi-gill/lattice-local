// Obsidian `Workspace` facade (Pattern 5, PLGN-05). Wraps the live Phase-1 `src/app/Workspace`
// (NOT a fork) and speaks Obsidian's vocabulary: the plugin view-type registry, sidebar leaves,
// the new events, `activeEditor`, and `updateOptions` (which reconfigures the CM pluginExtensions
// compartment — Pitfall 8). `app.workspace` is set to one of these by the loader plan that builds
// the App; until then this is the module the facade tests and that wiring drive.
//
// The registry translates Obsidian's `ViewCreator` into the model's generic `HostedViewFactory`:
// it instantiates the plugin's own ItemView/TextFileView (so `leaf.view instanceof Ex` holds),
// loads it, calls onOpen, and — for file-backed views — fires onLoadFile. The Svelte PluginViewHost
// mounts the resulting `containerEl` into a pane or sidebar tab.
import type { App, EventRef, WorkspaceLeaf as ObWorkspaceLeaf } from "obsidian";
import { getActiveEditor } from "../../app/active-editor";
import type { HostedView, Workspace, WorkspaceLeaf, WorkspaceSplit } from "../../app/Workspace";
import { FullCMEditorAdapter } from "./editor-adapter-ext";
import { updateAllLiveViews } from "./editor-fields";
import { register } from "./index";
// Importing view.ts registers View/ItemView/FileView/TextFileView into the obsidian registry.
import "./view";

/**
 * A view creator a plugin passes to `registerView`. Typed structurally (just `getViewType`) so BOTH
 * obsidian-typed plugin views AND Lattice's own shim View classes satisfy it — the obsidian `View`
 * type has `protected onOpen`, which a nominal interface could never match (TS protected-member
 * nominality). The host probes onOpen/onLoadFile/load at runtime via the richer cast below.
 */
export type PluginViewCreator = (leaf: ObWorkspaceLeaf) => { getViewType(): string };

/** The lifecycle surface the host drives on a plugin view instance (probed at runtime). */
interface HostedViewInstance {
  getViewType(): string;
  file?: unknown;
  app?: App;
  load?(): void;
  onOpen?(): Promise<void> | void;
  onLoadFile?(file: unknown): Promise<void> | void;
}

/** Obsidian `MarkdownFileInfo`-shaped active editor (what `workspace.activeEditor` returns). */
export interface ActiveEditorInfo {
  editor: FullCMEditorAdapter;
  file: ReturnType<Workspace["getActiveFile"]>;
  app: App;
}

export class WorkspaceFacade {
  readonly workspace: Workspace;
  /**
   * The App facade hosted views read as `this.app`. Mutable + optionally deferred because the App and
   * the facade are mutually referential (app.workspace === this facade, 05-14 convergence): a host
   * constructs the facade, creates the App with `workspace: facade`, then calls `bindApp(app)`.
   */
  app: App;

  constructor(workspace: Workspace, app?: App) {
    this.workspace = workspace;
    this.app = app as App;
  }

  /** Bind the App facade after construction (breaks the app<->facade reference cycle, 05-14). */
  bindApp(app: App): void {
    this.app = app;
  }

  // ---- layout accessors (Obsidian parity) ------------------------------

  get rootSplit(): WorkspaceSplit {
    return this.workspace.rootSplit;
  }

  get activeLeaf(): WorkspaceLeaf | null {
    return this.workspace.activeLeaf;
  }

  // ---- view-type registry (Pattern 5) ----------------------------------

  /** Obsidian `registerView(type, creator)`. Returns a disposer (Component kill substrate). */
  registerView(type: string, viewCreator: PluginViewCreator): () => void {
    return this.workspace.registerViewFactory(type, (leaf, file): HostedView => {
      // The leaf must carry the App before construction so `View`'s ctor can set `this.app`.
      leaf.app = this.app;
      const view = viewCreator(leaf as unknown as ObWorkspaceLeaf) as unknown as HostedViewInstance;
      view.app = this.app;
      // Instantiate with onOpen (Pattern 5); the Svelte host mounts containerEl into the pane.
      try {
        view.load?.();
      } catch {
        // a faulty onload must not abort hosting (PLGN-07)
      }
      void Promise.resolve(view.onOpen?.()).catch(() => undefined);
      if (file && typeof view.onLoadFile === "function") {
        void Promise.resolve(view.onLoadFile(file)).catch(() => undefined);
      }
      return view as unknown as HostedView;
    });
  }

  /** Obsidian `registerExtensions(exts, viewType)`: route openFile to the plugin view for each ext. */
  registerExtensions(extensions: string[], viewType: string): () => void {
    const disposers = extensions.map((ext) => this.workspace.registerExtensionView(ext.replace(/^\./, ""), viewType));
    return () => {
      for (const d of disposers) d();
    };
  }

  // ---- leaf queries / navigation ---------------------------------------

  getLeavesOfType(type: string): WorkspaceLeaf[] {
    return this.workspace.getLeavesOfType(type);
  }

  getLeaf(newLeaf?: boolean | "tab"): WorkspaceLeaf {
    return this.workspace.getLeaf(newLeaf);
  }

  /** Obsidian `getRightLeaf(false)`: a sidebar leaf (becomes one more Svelte sidebar tab). */
  getRightLeaf(split: boolean): WorkspaceLeaf {
    const leaf = this.workspace.getRightLeaf(split);
    leaf.app = this.app;
    return leaf;
  }

  /** Obsidian `revealLeaf`: focus / surface a leaf (sidebar tab or main pane). */
  revealLeaf(leaf: WorkspaceLeaf): Promise<void> {
    this.workspace.revealLeaf(leaf);
    return Promise.resolve();
  }

  iterateAllLeaves(callback: (leaf: WorkspaceLeaf) => void): void {
    this.workspace.iterateAllLeaves(callback);
  }

  getActiveFile(): ReturnType<Workspace["getActiveFile"]> {
    return this.workspace.getActiveFile();
  }

  /** Obsidian `getActiveViewOfType(ctor)`: the active leaf's view if it is an instance of `ctor`. */
  getActiveViewOfType<T>(ctor: abstract new (...args: never[]) => T): T | null {
    const v = this.workspace.activeLeaf?.view;
    return v instanceof ctor ? (v as T) : null;
  }

  onLayoutReady(cb: () => void): void {
    this.workspace.onLayoutReady(cb);
  }

  openLinkText(linktext: string, sourcePath: string, newLeaf?: boolean | "tab"): Promise<void> {
    return this.workspace.openLinkText(linktext, sourcePath, newLeaf);
  }

  // ---- editor integration ----------------------------------------------

  /** Obsidian `workspace.activeEditor`: a MarkdownFileInfo over the active CM view, or null. */
  get activeEditor(): ActiveEditorInfo | null {
    const view = getActiveEditor();
    if (!view) return null;
    return { editor: new FullCMEditorAdapter(view), file: this.workspace.getActiveFile(), app: this.app };
  }

  /**
   * Obsidian `workspace.updateOptions()`: push editor-option changes to every live editor. Lattice
   * routes it to the pluginExtensions compartment reconfigure, so a late `registerEditorExtension`
   * takes effect on already-open notes (Pitfall 8). Restored buffers re-apply on mount automatically.
   */
  updateOptions(): void {
    updateAllLiveViews();
  }

  // ---- events (delegate to the live workspace emitter) -----------------

  on(name: string, callback: (...args: unknown[]) => unknown, ctx?: unknown): EventRef {
    return this.workspace.on(name, callback, ctx) as unknown as EventRef;
  }

  off(name: string, callback: (...args: unknown[]) => unknown): void {
    this.workspace.off(name, callback);
  }

  offref(ref: EventRef): void {
    this.workspace.offref(ref as unknown as Parameters<Workspace["offref"]>[0]);
  }

  trigger(name: string, ...args: unknown[]): void {
    this.workspace.trigger(name, ...args);
  }

  /** css-change producer (the theme/appearance layer calls this when the active CSS changes). */
  triggerCssChange(): void {
    this.workspace.trigger("css-change");
  }
}

// Register the facade constructor name for completeness (plugins never `new Workspace()`, but the
// registry documents the surface). The App facade wires a live instance to `app.workspace`.
register("Workspace", WorkspaceFacade);
