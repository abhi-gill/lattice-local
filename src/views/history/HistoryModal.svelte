<script lang="ts">
  // NAV-12: version history dialog. Opens on uiBus "openHistory". Version text is untrusted: it is only ever
  // rendered by CodeMirror or by text interpolation (no raw HTML).
  import { onMount, tick } from "svelte";
  import { EditorState } from "@codemirror/state";
  import { EditorView } from "@codemirror/view";
  import { markdown } from "@codemirror/lang-markdown";
  import { defaultHighlightStyle, syntaxHighlighting } from "@codemirror/language";
  import type { Services } from "../../app/services";
  import { uiBus } from "../../app/ui-bus";
  import { getActiveEditor } from "../../app/active-editor";
  import { restoreVersion } from "../../editor/restore";
  import { listHistory, readHistory, snapshotNow } from "../../ipc/history";
  import Modal from "../Modal.svelte";
  import { HistoryModel, type HistoryIpc } from "./history-model";

  type MergeModule = { unifiedMergeView: (cfg: { original: string }) => import("@codemirror/state").Extension };

  let {
    services,
    ipc = { list: listHistory, read: readHistory },
    snapshot = snapshotNow,
    // The diff engine is only fetched when "Show changes" is used.
    loadMerge = () => import("@codemirror/merge") as Promise<MergeModule>,
    clock = Date.now,
    copy = (t: string) => navigator.clipboard.writeText(t),
  }: {
    services: Services;
    ipc?: HistoryIpc;
    snapshot?: (path: string) => Promise<boolean>;
    loadMerge?: () => Promise<MergeModule>;
    clock?: () => number;
    copy?: (text: string) => Promise<void>;
  } = $props();

  let open = $state(false);
  let path = $state("");
  let model = $state.raw<HistoryModel | null>(null);
  let loaded = $state(false);
  let ver = $state(0); // bumps when the (non-reactive) model finishes loading
  let selected = $state(0);
  let versionText = $state<string | null>(null);
  let message = $state<string | null>(null);
  let confirming = $state(false);
  let showChanges = $state(false);
  let previewHost = $state<HTMLDivElement | undefined>();

  const groups = $derived((void ver, model ? model.groups() : []));
  const flat = $derived((void ver, model ? model.flat() : []));
  const current = $derived(flat[selected]);

  function show() {
    if (open) return;
    const file = services.workspace.getActiveFile();
    if (!file) return;
    path = file.path;
    model = new HistoryModel(ipc, clock);
    loaded = false;
    selected = 0;
    versionText = null;
    message = null;
    confirming = false;
    showChanges = false;
    open = true;
    void model.load(path).then(() => {
      loaded = true;
      ver++;
      void select(0);
    });
  }

  function close() {
    open = false;
    model = null;
    versionText = null;
  }

  async function select(i: number) {
    selected = i;
    confirming = false;
    message = null;
    const row = flat[i];
    if (!row || !model) {
      versionText = null;
      return;
    }
    const id = row.id;
    try {
      const text = await model.text(id);
      if (flat[selected]?.id === id) versionText = text;
    } catch (e) {
      if (flat[selected]?.id === id) {
        versionText = null;
        message = e instanceof Error ? e.message : "This version could not be read.";
      }
    }
  }

  const currentText = (): string => {
    const entry = services.bufferStore.peek(path);
    const view = entry?.view ?? getActiveEditor();
    return view?.state.sliceDoc() ?? entry?.state.sliceDoc() ?? "";
  };

  async function doCopy() {
    if (versionText === null) return;
    try {
      await copy(versionText);
      message = "Copied to clipboard.";
    } catch {
      message = "Could not copy to the clipboard.";
    }
  }

  async function doRestore() {
    confirming = false;
    if (versionText === null) return;
    const entry = services.bufferStore.peek(path);
    const view = entry?.view ?? getActiveEditor();
    if (!entry || !view) {
      message = "Open the note in an editor to restore a version.";
      return;
    }
    try {
      await restoreVersion({ view, meta: entry.meta, save: entry.save, path, versionText, snapshotNow: snapshot });
      close();
    } catch (e) {
      message = e instanceof Error && e.message === "read-only" ? "This note is read-only and cannot be restored." : "Restore failed.";
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.isComposing) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      void select(Math.min(flat.length - 1, selected + 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      void select(Math.max(0, selected - 1));
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (versionText === null) return;
      if (confirming) void doRestore();
      else confirming = true;
    } else if (e.key === "Escape" && confirming) {
      e.preventDefault();
      e.stopPropagation();
      confirming = false;
    }
  }

  onMount(() => {
    const ref = uiBus.on("openHistory", show);
    return () => uiBus.offref(ref);
  });

  // Preview / diff: a small read-only CM6 instance (no Live Preview).
  $effect(() => {
    const host = previewHost;
    const text = versionText;
    const diff = showChanges;
    if (!host || text === null) return;
    let view: EditorView | null = null;
    let cancelled = false;
    void (async () => {
      const base = [
        markdown(),
        syntaxHighlighting(defaultHighlightStyle),
        EditorState.readOnly.of(true),
        EditorView.editable.of(false),
        EditorView.lineWrapping,
      ];
      let doc = text;
      const extensions = [...base];
      if (diff) {
        try {
          const merge = await loadMerge();
          // Shows what changed from the selected version to the current text.
          doc = currentText();
          extensions.push(merge.unifiedMergeView({ original: text }));
        } catch {
          message = "Could not load the diff view.";
        }
      }
      if (cancelled) return;
      view = new EditorView({ state: EditorState.create({ doc, extensions }), parent: host });
    })();
    return () => {
      cancelled = true;
      view?.destroy();
    };
  });

  $effect(() => {
    if (!open) return;
    void selected;
    void tick().then(() => document.querySelector('[data-testid="history-item"][aria-selected="true"]')?.scrollIntoView?.({ block: "nearest" }));
  });
</script>

{#if open}
  <Modal label="Version history" onclose={close} class="lattice-history">
    <div class="lattice-history-title">Version history: {path}</div>
    {#if !loaded}
      <div class="lattice-palette-empty">Loading...</div>
    {:else if flat.length === 0}
      <div class="lattice-palette-empty" data-testid="history-empty">
        No previous versions yet. Versions are saved at most every 5 minutes and kept for 7 days.
      </div>
      {#if model?.loadError}<div class="lattice-history-msg">{model.loadError}</div>{/if}
    {:else}
      <div class="lattice-history-body">
        <div
          class="lattice-history-list"
          role="listbox"
          aria-label="Versions"
          tabindex="0"
          data-autofocus
          data-testid="history-list"
          {onkeydown}
        >
          {#each groups as g (g.label)}
            <div class="lattice-history-day">{g.label}</div>
            {#each g.rows as row (row.id)}
              <!-- svelte-ignore a11y_click_events_have_key_events -->
              <div
                class="lattice-palette-item"
                role="option"
                tabindex="-1"
                data-testid="history-item"
                aria-selected={current?.id === row.id}
                onclick={() => void select(flat.findIndex((r) => r.id === row.id))}
              >
                <span class="lattice-palette-name">{row.time}</span>
                <span class="lattice-switcher-path">{row.size}</span>
              </div>
            {/each}
          {/each}
        </div>
        <div class="lattice-history-preview">
          <div class="lattice-history-actions">
            <button type="button" data-testid="history-changes" aria-pressed={showChanges} onclick={() => (showChanges = !showChanges)}>
              {showChanges ? "Hide changes" : "Show changes"}
            </button>
            <button type="button" data-testid="history-copy" disabled={versionText === null} onclick={() => void doCopy()}>Copy</button>
            <button type="button" data-testid="history-restore" disabled={versionText === null} onclick={() => (confirming = true)}>Restore</button>
            <button type="button" data-testid="history-close" onclick={close}>Close</button>
          </div>
          {#if confirming}
            <div class="lattice-history-confirm" role="alert" data-testid="history-confirm">
              Restore this version? Current text is saved first.
              <button type="button" data-testid="history-confirm-yes" onclick={() => void doRestore()}>Restore</button>
              <button type="button" onclick={() => (confirming = false)}>Cancel</button>
            </div>
          {/if}
          {#if message}<div class="lattice-history-msg" data-testid="history-message">{message}</div>{/if}
          <div class="lattice-history-editor" data-testid="history-preview" bind:this={previewHost}></div>
        </div>
      </div>
    {/if}
  </Modal>
{/if}
