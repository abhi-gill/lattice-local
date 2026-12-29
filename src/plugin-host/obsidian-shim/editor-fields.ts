// Shim-owned editor-field family + the `pluginExtensions` Compartment (05-12, Pattern 5, Pitfall 8).
//
// Pitfall 2 (load-bearing): every field/compartment here is built from the editor's OWN
// `@codemirror/state`. The bundler dedupes this specifier to the single module instance that
// src/editor/extensions.ts imports AND that cm-modules.ts hands plugins via `require("@codemirror/
// state")`. So a field defined here has ONE identity across the editor and every plugin — a plugin
// doing `view.state.field(editorInfoField)` reads the same field the editor stored. A second copy
// of @codemirror/state would make every plugin editor-extension silently invalid.
//
// Pitfall 8 (load-bearing): `registerEditorExtension` after a note was opened must still take
// effect. The three mechanisms below cover both cases:
//   1. LIVE views            -> `updateAllLiveViews()` reconfigures every mounted EditorView now.
//   2. RESTORED (stale) states -> a mount-sync ViewPlugin re-applies the current registry whenever a
//      cached BufferStore EditorState is remounted (the 01-13 mode-sync pattern: sync on mount).
// `workspace.updateOptions()` drives (1); (2) is automatic because mounting runs the ViewPlugin ctor.
import { Compartment, StateEffect, StateField, type Extension } from "@codemirror/state";
import { EditorView, ViewPlugin, type PluginValue } from "@codemirror/view";

/** Minimal Obsidian `MarkdownFileInfo`-shaped payload plugins read off `editorInfoField`. */
export interface EditorInfo {
  app?: unknown;
  editor?: unknown;
  file?: unknown;
}

const setInfo = StateEffect.define<EditorInfo | null>();

/**
 * `editorInfoField` — holds the owning view's MarkdownFileInfo. Obsidian plugins (obsidian-git,
 * iconize) read `view.state.field(editorInfoField)` to reach the file/editor. Defaults to null;
 * the host sets it via `setEditorInfo` when a view mounts with a known file context.
 */
export const editorInfoField = StateField.define<EditorInfo | null>({
  create: () => null,
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setInfo)) return e.value;
    return value;
  },
});

/** Dispatchable effect that sets `editorInfoField` (used by the view host once a file is attached). */
export function setEditorInfo(info: EditorInfo | null): StateEffect<EditorInfo | null> {
  return setInfo.of(info);
}

const setEditor = StateEffect.define<EditorView | null>();

/**
 * `editorEditorField` — holds the live `EditorView`. Populated by the mount-sync ViewPlugin so a
 * plugin can reach the raw CM view from any state it owns (parity with Obsidian's field).
 */
export const editorEditorField = StateField.define<EditorView | null>({
  create: () => null,
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setEditor)) return e.value;
    return value;
  },
});

/**
 * `editorLivePreviewField` — `true` when the editor is in Live Preview. Lattice's editor is Live
 * Preview by default (source/reading are mode-compartment reconfigures), so this reports `true`;
 * plugins read it to branch LP-specific rendering.
 */
export const editorLivePreviewField = StateField.define<boolean>({
  create: () => true,
  update: (v) => v,
});

/** The compartment holding plugin-registered editor extensions, composed into `buildExtensions`. */
export const pluginExtensionsCompartment = new Compartment();

/** Registry of plugin-provided editor extensions (shared array; order = registration order). */
const registered: Extension[] = [];

/** Every mounted EditorView that carries the compartment (tracked by the mount-sync ViewPlugin). */
const liveViews = new Set<EditorView>();

/** A snapshot of the current plugin-extension registry (fresh array each call). */
export function currentPluginExtensions(): Extension[] {
  return registered.slice();
}

/**
 * Register a plugin editor extension. Adds it to the compartment array and immediately reconfigures
 * every live view (so a late `registerEditorExtension` is NOT a no-op — Pitfall 8). Returns a
 * disposer that removes it and re-reconfigures (ties into the Component kill substrate, Pattern 4).
 */
export function registerEditorExtension(extension: Extension): () => void {
  registered.push(extension);
  updateAllLiveViews();
  return () => {
    const i = registered.indexOf(extension);
    if (i < 0) return;
    registered.splice(i, 1);
    updateAllLiveViews();
  };
}

/** Reconfigure one view's compartment to the current registry. */
export function applyPluginExtensions(view: EditorView): void {
  view.dispatch({ effects: pluginExtensionsCompartment.reconfigure(currentPluginExtensions()) });
}

/** Reconfigure EVERY live view (what `workspace.updateOptions()` calls). No-op with no live views. */
export function updateAllLiveViews(): void {
  for (const view of liveViews) applyPluginExtensions(view);
}

/**
 * Mount-sync ViewPlugin (Pitfall 8 / the 01-13 pattern): tracks the view for `updateAllLiveViews`
 * and, on mount, re-applies the current registry so a cached (restored) EditorState picks up
 * extensions registered after it was built. The reconfigure is scheduled in a microtask because a
 * view cannot dispatch during its own construction. It is skipped when the registry is empty so the
 * plugin-free app pays zero extra transactions (no Phase-1 regression).
 */
class MountSync implements PluginValue {
  private readonly view: EditorView;

  constructor(view: EditorView) {
    this.view = view;
    liveViews.add(view);
    if (registered.length === 0) return;
    queueMicrotask(() => {
      if (!liveViews.has(this.view)) return;
      this.view.dispatch({
        effects: [pluginExtensionsCompartment.reconfigure(currentPluginExtensions()), setEditor.of(this.view)],
      });
    });
  }

  destroy(): void {
    liveViews.delete(this.view);
  }
}

const mountSync = ViewPlugin.fromClass(MountSync);

/**
 * The editor-field family + the pluginExtensions compartment + the mount-sync hook, as a single
 * extension bundle `buildExtensions` splices in. The compartment is seeded with the CURRENT registry
 * so a state built after a plugin registers already carries that plugin's extension.
 */
export function pluginHostEditorExtensions(): Extension[] {
  return [
    editorInfoField,
    editorEditorField,
    editorLivePreviewField,
    pluginExtensionsCompartment.of(currentPluginExtensions()),
    mountSync,
  ];
}

/** Test seam: drop all registered extensions (never used in production). */
export function __resetPluginExtensions(): void {
  registered.length = 0;
  updateAllLiveViews();
}
