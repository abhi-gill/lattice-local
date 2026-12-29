// Obsidian view classes plugins subclass (Pattern 5, PLGN-05): View -> ItemView -> FileView ->
// EditableFileView -> TextFileView. Registered into the obsidian module registry so a plugin's
// `class Ex extends ItemView` / `extends TextFileView` resolves to THESE classes — which is what
// makes `leaf.view instanceof Ex` work: the view host stores the plugin's own instance on the leaf.
//
// Every element is built with document.createElement / textContent (L-09 HTML-sink ban governs our
// shim code, D-01). TextFileView's reads/writes go through `this.app.vault` (the VaultFacade), so
// they reuse the Phase-1 sha conflict model + WriteLog — never re-serialising (T-05-12-3).
// `WorkspaceLeaf` is the obsidian TYPE plugins import; at runtime it is the live src/app leaf the
// view host passes in (structurally compatible — the registry casts). Views read `this.app` off it.
import type { App, IconName, Scope, WorkspaceLeaf } from "obsidian";
import type { TFile } from "../../model/TFile";
import { Component } from "./component";
import { register } from "./index";

/** Minimal local debounce (Obsidian's `requestSave` is a 2s debounce); no `moment`/obsidian import. */
function debounce(fn: () => void, ms: number): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  return () => {
    if (timer) clearTimeout(timer);
    timer = setTimeout(fn, ms);
  };
}

/** Obsidian `View` base: a Component with app/leaf/containerEl and the open/close/state lifecycle. */
export abstract class View extends Component {
  app: App;
  icon: IconName = "document";
  navigation = true;
  leaf: WorkspaceLeaf;
  containerEl: HTMLElement;
  scope: Scope | null = null;
  /** HostedView contract (src/app/Workspace): fileless views report null; FileView overrides. */
  file: TFile | null = null;

  constructor(leaf: WorkspaceLeaf) {
    super();
    this.leaf = leaf;
    // The leaf carries the App facade (set by the workspace facade before construction).
    this.app = (leaf as unknown as { app?: App }).app as App;
    this.containerEl = document.createElement("div");
    this.containerEl.classList.add("workspace-leaf-content");
  }

  abstract getViewType(): string;
  abstract getDisplayText(): string;

  getIcon(): IconName {
    return this.icon;
  }

  /** Overridden by plugins; the view host calls it on mount. */
  onOpen(): Promise<void> {
    return Promise.resolve();
  }

  /** Overridden by plugins; the view host calls it on unmount. */
  onClose(): Promise<void> {
    return Promise.resolve();
  }

  getState(): Record<string, unknown> {
    return { type: this.getViewType() };
  }

  setState(_state: unknown, _result: { history: boolean }): Promise<void> {
    void _state;
    void _result;
    return Promise.resolve();
  }

  getEphemeralState(): Record<string, unknown> {
    return {};
  }

  setEphemeralState(_state: unknown): void {
    void _state;
  }

  onResize(): void {}

  onPaneMenu(_menu: unknown, _source: string): void {
    void _menu;
    void _source;
  }
}

/** Obsidian `ItemView`: adds `contentEl` (where plugins build their UI) and `addAction`. */
export abstract class ItemView extends View {
  contentEl: HTMLElement;

  constructor(leaf: WorkspaceLeaf) {
    super(leaf);
    this.contentEl = document.createElement("div");
    this.contentEl.classList.add("view-content");
    this.containerEl.appendChild(this.contentEl);
  }

  addAction(icon: string, title: string, callback: (evt: MouseEvent) => unknown): HTMLElement {
    const el = document.createElement("a");
    el.classList.add("view-action");
    el.setAttribute("aria-label", title);
    el.setAttribute("data-icon", icon);
    el.addEventListener("click", (evt) => callback(evt));
    return el;
  }
}

/** Obsidian `FileView`: an ItemView bound to a file. */
export abstract class FileView extends ItemView {
  allowNoFile = false;
  override navigation = true;

  getDisplayText(): string {
    return this.file?.basename ?? "No file";
  }

  override getState(): Record<string, unknown> {
    return { type: this.getViewType(), file: this.file?.path ?? null };
  }

  async onLoadFile(file: TFile): Promise<void> {
    this.file = file;
  }

  async onUnloadFile(_file: TFile): Promise<void> {
    void _file;
  }

  async onRename(file: TFile): Promise<void> {
    this.file = file;
  }

  canAcceptExtension(_extension: string): boolean {
    void _extension;
    return true;
  }
}

/** Obsidian `EditableFileView` (a marker subclass in the hierarchy). */
export abstract class EditableFileView extends FileView {}

/** The vault surface a TextFileView needs off `this.app.vault` (VaultFacade satisfies it). */
interface VaultReadWrite {
  read(file: TFile): Promise<string>;
  modify(file: TFile, data: string): Promise<void>;
}

/**
 * Obsidian `TextFileView`: in-memory `data` synced to disk via getViewData/setViewData, with
 * loadFile/save/clear and a debounced `requestSave`. Reads/writes delegate to `app.vault`
 * (VaultFacade) so the Phase-1 sha conflict model + WriteLog are reused verbatim (T-05-12-3).
 */
export abstract class TextFileView extends EditableFileView {
  data = "";
  requestSave: () => void;

  constructor(leaf: WorkspaceLeaf) {
    super(leaf);
    this.requestSave = debounce(() => void this.save(), 2000);
  }

  private vault(): VaultReadWrite {
    const vault = (this.app as unknown as { vault?: VaultReadWrite }).vault;
    if (!vault) throw new Error("TextFileView requires app.vault (VaultFacade).");
    return vault;
  }

  override async onLoadFile(file: TFile): Promise<void> {
    this.file = file;
    const data = await this.vault().read(file);
    this.data = data;
    this.setViewData(data, true);
  }

  override async onUnloadFile(_file: TFile): Promise<void> {
    void _file;
    await this.save();
  }

  /** Save the current editor contents to disk (reuses the sha/WriteLog conflict model). */
  async save(clear = false): Promise<void> {
    if (!this.file) return;
    const data = this.getViewData();
    await this.vault().modify(this.file, data);
    this.data = data;
    if (clear) this.clear();
  }

  abstract getViewData(): string;
  abstract setViewData(data: string, clear: boolean): void;
  abstract clear(): void;
}

// Register the classes so a plugin's `extends ItemView` / `extends TextFileView` resolves here
// (tier-1 of the obsidian module registry, 05-10). Idempotent.
register("View", View);
register("ItemView", ItemView);
register("FileView", FileView);
register("EditableFileView", EditableFileView);
register("TextFileView", TextFileView);
