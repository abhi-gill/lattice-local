<script lang="ts">
  // CM6 source editor host bound to one leaf. The EditorView lives in a plain `let` (NOT $state):
  // making it reactive would proxy it (Pitfall 6). The buffer entry owns undo history and
  // unsaved edits; we hand the view's state back to it before the view goes away (T-01-27).
  import { onMount } from "svelte";
  import { EditorView } from "@codemirror/view";
  import "../../editor/editor.css";
  import { CMEditorAdapter } from "../../editor/editor-adapter";
  import { setMode } from "../../editor/extensions";
  import { refreshLinks } from "../../editor/links/wikilink-display";
  import { toggleReadingView, toggleSourceMode } from "../../app/editor-commands";
  import type { SaveState } from "../../editor/save";
  import type { BufferEntry } from "../../app/BufferStore";
  import type { Services } from "../../app/services";
  import { MarkdownViewModel, type WorkspaceLeaf } from "../../app/Workspace";
  import { clearActiveEditor, notifyEditorUpdate, setActiveEditor } from "../../app/active-editor";
  import { uiBus } from "../../app/ui-bus";
  import { getAppState, setAppState } from "../../ipc/state";
  import PropertiesPanel from "../../editor/properties/PropertiesPanel.svelte";
  import ConflictBanner from "./ConflictBanner.svelte";
  import ReadOnlyBanner from "./ReadOnlyBanner.svelte";

  let { leaf, services }: { leaf: WorkspaceLeaf; services: Services } = $props();

  let host: HTMLDivElement;
  let entry = $state<BufferEntry | null>(null);
  let status = $state<SaveState>("clean");
  let mode = $state<"live" | "source" | "reading">("live");
  // $state.raw: the EditorView must never be proxied (Pitfall 6). `tick` re-parses the frontmatter.
  let panelView = $state.raw<EditorView | null>(null);
  let tick = $state(0);
  let tickTimer: ReturnType<typeof setTimeout> | undefined;
  let layoutTimer: ReturnType<typeof setTimeout> | undefined;
  const propsKv = { get: getAppState, set: setAppState };

  onMount(() => {
    const model = leaf.view;
    if (!(model instanceof MarkdownViewModel)) return;
    const e = model.entry;
    const store = services.bufferStore;
    const leafId = leaf.id; // props can read null while the component tears down
    const path = e.meta.path;
    // Layout persistence listens for cursor/scroll changes through one debounced event.
    const notifyLayout = () => {
      clearTimeout(layoutTimer);
      layoutTimer = setTimeout(() => services.workspace.trigger("editor-state-change"), 300);
    };
    // A dispatch wrapper (not a state extension) keeps the shared buffer state free of per-leaf listeners.
    // Start from the live text of any sibling view: the detached state can be stale (peer-sync).
    const v: EditorView = new EditorView({
      state: store.currentState(path) ?? e.state,
      parent: host,
      dispatch: (tr) => {
        v.update([tr]);
        if (tr.docChanged) {
          clearTimeout(tickTimer);
          tickTimer = setTimeout(() => tick++, 100);
        }
        if (tr.docChanged || tr.selection) notifyLayout();
        if (tr.docChanged || tr.selection) notifyEditorUpdate(v);
      },
    });
    const scrollFraction = () => {
      const sc = v.scrollDOM;
      const max = sc.scrollHeight - sc.clientHeight;
      return max > 0 ? sc.scrollTop / max : 0;
    };
    const onScroll = () => notifyLayout();
    v.scrollDOM.addEventListener("scroll", onScroll, { passive: true });
    model.capture = () => {
      const r = v.state.selection.main;
      return { selection: { anchor: r.anchor, head: r.head }, scroll: scrollFraction() };
    };
    panelView = v;
    model.editorView = v;
    store.registerView(path, leafId, v);
    // The buffer state is shared across leaves, so sync the decorations to this leaf's mode.
    mode = model.mode;
    setMode(v, model.mode);
    entry = e;
    status = e.save.state;
    const off = e.save.onChange((s) => {
      status = s;
    });
    // Unresolved styling follows the metadata cache (links resolve as the index fills / files change).
    const onResolved = () => v.dispatch({ effects: refreshLinks.of(null) });
    const resolvedRef = services.metadataCache.on("resolved", onResolved);
    // Editor commands act on the active leaf's adapter.
    const provider = () => (services.workspace.activeLeaf === leaf ? new CMEditorAdapter(v) : null);
    services.commands.setEditorProvider(provider);
    // Restored cursor / scroll (selection only: restoring must never edit the document).
    const sel = model.pendingSelection;
    if (sel) {
      const n = v.state.doc.length;
      v.dispatch({ selection: { anchor: Math.min(sel.anchor, n), head: Math.min(sel.head, n) } });
      model.pendingSelection = null;
    }
    const frac = model.pendingScroll;
    if (frac !== null) {
      model.pendingScroll = null;
      const raf = globalThis.requestAnimationFrame ?? ((f: () => void) => setTimeout(f, 0));
      raf(() => {
        const sc = v.scrollDOM;
        sc.scrollTop = frac * Math.max(0, sc.scrollHeight - sc.clientHeight);
      });
    }
    // Publish this editor as the active one (outline, status bar) while its leaf is active.
    const syncActive = () => {
      if (services.workspace.activeLeaf === leaf) setActiveEditor(v);
      else clearActiveEditor(v);
    };
    const activeRef = services.workspace.on("active-leaf-change", syncActive);
    syncActive();
    // The header and Properties panel follow mode changes made by commands/hotkeys.
    const modeRef = services.workspace.on("layout-change", () => {
      mode = model.mode;
    });
    const cur = model.pendingCursor;
    if (cur) {
      const doc = v.state.doc;
      const line = doc.line(Math.min(Math.max(cur.line, 0), doc.lines - 1) + 1);
      const from = line.from + Math.min(cur.col, line.length);
      const to = cur.len ? Math.min(from + cur.len, line.to) : from;
      v.dispatch({
        selection: { anchor: from, head: to },
        effects: EditorView.scrollIntoView(from, { y: cur.len ? "center" : "start" }),
      });
      if (cur.len) v.focus(); // a search jump: the selection is only painted while the editor has focus
      model.pendingCursor = null;
    }
    return () => {
      clearTimeout(tickTimer);
      clearTimeout(layoutTimer);
      const last = model.capture?.();
      if (last) {
        model.lastSelection = last.selection;
        model.lastScroll = last.scroll;
      }
      model.capture = null;
      v.scrollDOM.removeEventListener("scroll", onScroll);
      services.workspace.offref(modeRef);
      services.workspace.offref(activeRef);
      clearActiveEditor(v);
      panelView = null;
      off();
      services.metadataCache.offref(resolvedRef);
      services.commands.clearEditorProvider(provider);
      e.state = v.state;
      store.unregisterView(e.meta.path, leafId);
      if (e.view === v) e.view = null;
      if (model.editorView === v) model.editorView = null;
      v.destroy();
      void e.save.flush();
    };
  });

  function toggle() {
    toggleSourceMode(services);
    const m = leaf.view;
    if (m instanceof MarkdownViewModel) mode = m.mode;
  }

  function toggleReading() {
    toggleReadingView(services, leaf);
    const m = leaf.view;
    if (m instanceof MarkdownViewModel) mode = m.mode;
  }
</script>

<div class="lattice-editor-host" data-testid="markdown-view">
  <div class="lattice-view-header">
    <button
      type="button"
      class="lattice-mode-toggle"
      data-testid="mode-toggle"
      aria-pressed={mode === "source"}
      title="Toggle Live Preview/Source mode"
      disabled={mode === "reading"}
      onclick={toggle}>{mode === "source" ? "Source" : mode === "reading" ? "Reading" : "Live Preview"}</button>
    <button
      type="button"
      class="lattice-mode-toggle"
      data-testid="reading-toggle"
      aria-pressed={mode === "reading"}
      title="Toggle reading view"
      onclick={toggleReading}>{mode === "reading" ? "Edit" : "Reading view"}</button>
    <button
      type="button"
      class="lattice-mode-toggle"
      data-testid="split-right"
      title="Split right"
      onclick={() => services.workspace.splitLeaf(leaf, "vertical")}>&#9703;</button>
    <button
      type="button"
      class="lattice-mode-toggle"
      data-testid="split-down"
      title="Split down"
      onclick={() => services.workspace.splitLeaf(leaf, "horizontal")}>&#9636;</button>
    <button
      type="button"
      class="lattice-mode-toggle"
      data-testid="open-history"
      title="Version history"
      aria-label="Version history"
      onclick={() => uiBus.trigger("openHistory")}>&#128339;</button>
  </div>
  {#if entry && entry.meta.readOnly}
    <ReadOnlyBanner reason={entry.meta.readOnlyReason} />
  {/if}
  {#if entry && status === "conflict"}
    <ConflictBanner controller={entry.save} path={entry.meta.path} />
  {/if}
  {#if mode !== "reading"}
    <PropertiesPanel view={panelView} {tick} kv={propsKv} />
  {/if}
  <div class="lattice-editor-mount" bind:this={host}></div>
</div>
