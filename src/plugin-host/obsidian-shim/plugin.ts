// Plugin — Component plus the Obsidian plugin lifecycle surface (Pattern 4, D-01/D-09).
//
// Every `add*`/`register*` method pushes a matching disposer onto the Component stack, so
// `unload()` reverses the whole plugin (the kill substrate). The effects themselves are delegated
// to a `PluginHost` the loader attaches: facades registered by later plans (command registry,
// view host, CM-extension compartment, settings host …) provide the real sinks, each returning a
// disposer. Until a facade is wired, a method is a no-op that still records a (no-op) disposer, so
// lifecycle reversal is always correct.
//
// `loadData`/`saveData` route through the `plugin_data` broker via src/ipc, authenticated by the
// per-activation token on the host (D-05/D-09) — never by a JS-supplied id, never by touching
// @tauri-apps directly (D-04).
import type { Extension } from "@codemirror/state";
import type {
  App,
  Command,
  EditorSuggest,
  HoverLinkSource,
  IconName,
  MarkdownPostProcessor,
  MarkdownPostProcessorContext,
  PluginManifest,
  PluginSettingTab,
  ViewCreator,
} from "obsidian";
import { pluginData } from "../../ipc/plugins";
import { Component } from "./component";

/**
 * The services sink a plugin's lifecycle methods delegate to. The loader builds one per activation
 * (carrying the Rust-minted token). Every method returns a disposer the Plugin registers so
 * `unload()` reverses it. All effect methods are optional: a missing one means "no facade wired
 * yet" and degrades to a no-op disposer, never a crash.
 */
export interface PluginHost {
  /** Rust-minted per-activation token (D-05). The only identity the brokers trust. */
  token: string;
  pluginId: string;
  addCommand?(command: Command): () => void;
  removeCommand?(commandId: string): void;
  addRibbonIcon?(icon: string, title: string, callback: (evt: MouseEvent) => unknown): { el: HTMLElement; dispose: () => void };
  addStatusBarItem?(): { el: HTMLElement; dispose: () => void };
  addSettingTab?(tab: PluginSettingTab): () => void;
  registerView?(type: string, viewCreator: ViewCreator): () => void;
  registerExtensions?(extensions: string[], viewType: string): () => void;
  registerEditorExtension?(extension: Extension): () => void;
  registerEditorSuggest?(editorSuggest: EditorSuggest<unknown>): () => void;
  registerMarkdownPostProcessor?(postProcessor: MarkdownPostProcessor, sortOrder?: number): () => void;
  registerHoverLinkSource?(id: string, info: HoverLinkSource): () => void;
}

const NOOP_DISPOSE = (): void => {};

/** Host attachment lives off the instance so the Obsidian `(app, manifest)` ctor shape is preserved. */
const HOSTS = new WeakMap<Plugin, PluginHost>();

/** The loader calls this after construction, before `onload()`, to wire the plugin's effect sinks. */
export function setPluginHost(plugin: Plugin, host: PluginHost): void {
  HOSTS.set(plugin, host);
}

function hostOf(plugin: Plugin): PluginHost | undefined {
  return HOSTS.get(plugin);
}

export class Plugin extends Component {
  readonly app: App;
  readonly manifest: PluginManifest;
  settings?: unknown;

  constructor(app: App, manifest: PluginManifest) {
    super();
    this.app = app;
    this.manifest = manifest;
  }

  override onload(): void | Promise<void> {}

  addCommand(command: Command): Command {
    // Obsidian prefixes command id/name with the plugin id/name.
    const prefixed: Command = { ...command, id: `${this.manifest.id}:${command.id}` };
    const host = hostOf(this);
    const dispose = host?.addCommand?.(prefixed) ?? NOOP_DISPOSE;
    this.register(dispose);
    return prefixed;
  }

  removeCommand(commandId: string): void {
    hostOf(this)?.removeCommand?.(`${this.manifest.id}:${commandId}`);
  }

  addRibbonIcon(icon: IconName, title: string, callback: (evt: MouseEvent) => unknown): HTMLElement {
    const made = hostOf(this)?.addRibbonIcon?.(icon, title, callback);
    const el = made?.el ?? document.createElement("div");
    this.register(made?.dispose ?? (() => el.remove()));
    return el;
  }

  addStatusBarItem(): HTMLElement {
    const made = hostOf(this)?.addStatusBarItem?.();
    const el = made?.el ?? document.createElement("div");
    this.register(made?.dispose ?? (() => el.remove()));
    return el;
  }

  addSettingTab(settingTab: PluginSettingTab): void {
    const dispose = hostOf(this)?.addSettingTab?.(settingTab) ?? NOOP_DISPOSE;
    this.register(dispose);
  }

  registerView(type: string, viewCreator: ViewCreator): void {
    const dispose = hostOf(this)?.registerView?.(type, viewCreator) ?? NOOP_DISPOSE;
    this.register(dispose);
  }

  registerExtensions(extensions: string[], viewType: string): void {
    const dispose = hostOf(this)?.registerExtensions?.(extensions, viewType) ?? NOOP_DISPOSE;
    this.register(dispose);
  }

  registerEditorExtension(extension: Extension): void {
    const dispose = hostOf(this)?.registerEditorExtension?.(extension) ?? NOOP_DISPOSE;
    this.register(dispose);
  }

  registerEditorSuggest(editorSuggest: EditorSuggest<unknown>): void {
    const dispose = hostOf(this)?.registerEditorSuggest?.(editorSuggest) ?? NOOP_DISPOSE;
    this.register(dispose);
  }

  registerMarkdownPostProcessor(postProcessor: MarkdownPostProcessor, sortOrder?: number): MarkdownPostProcessor {
    const dispose = hostOf(this)?.registerMarkdownPostProcessor?.(postProcessor, sortOrder) ?? NOOP_DISPOSE;
    this.register(dispose);
    return postProcessor;
  }

  registerHoverLinkSource(id: string, info: HoverLinkSource): void {
    const dispose = hostOf(this)?.registerHoverLinkSource?.(id, info) ?? NOOP_DISPOSE;
    this.register(dispose);
  }

  /** Load settings from `<vault>/.obsidian/plugins/<id>/data.json` via the plugin_data broker (D-09). */
  async loadData(): Promise<unknown> {
    const host = hostOf(this);
    if (!host) throw new Error(`loadData() requires an activated plugin host (${this.manifest.id}).`);
    const out = await pluginData(host.token, { op: "get" });
    return out.data ?? null;
  }

  /** Persist settings via the plugin_data broker; atomic + size-capped in Rust (D-09). */
  async saveData(data: unknown): Promise<void> {
    const host = hostOf(this);
    if (!host) throw new Error(`saveData() requires an activated plugin host (${this.manifest.id}).`);
    await pluginData(host.token, { op: "save", data });
  }
}

// Keep the unused-type imports honest: these document the exact post-processor context shape the
// host supplies to `registerMarkdownPostProcessor` handlers.
export type { MarkdownPostProcessorContext };
