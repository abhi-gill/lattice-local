<script lang="ts">
  // NAV-06: Obsidian-style quick switcher. Opens on uiBus "openSwitcher"; all text is interpolated (no raw HTML).
  import { onMount, tick } from "svelte";
  import type { Services } from "../../app/services";
  import { uiBus } from "../../app/ui-bus";
  import { createNoteForLink } from "../../app/link-commands";
  import { visibleRange } from "../palette/palette-model";
  import Modal from "../Modal.svelte";
  import { aliasesOf, canCreate, createSwitcher, type SwitcherEntry, type SwitcherNote } from "./switcher-model";

  let { services }: { services: Services } = $props();

  let open = $state(false);
  let query = $state("");
  let selected = $state(0);
  let notes = $state.raw<SwitcherNote[]>([]);
  let switcher = $state.raw<ReturnType<typeof createSwitcher> | null>(null);

  const items = $derived<SwitcherEntry[]>(switcher ? switcher.items(query) : []);
  const range = $derived(visibleRange(items.length, selected));
  const shown = $derived(items.slice(range.start, range.end));

  function show() {
    if (open) return;
    notes = services.vault.getMarkdownFiles().map((f) => ({
      path: f.path,
      basename: f.basename,
      aliases: aliasesOf(services.metadataCache.getFileCache(f)?.frontmatter),
    }));
    const active = services.workspace.getActiveFile()?.path ?? null;
    switcher = createSwitcher(notes, services.workspace.getRecentFiles(20), active);
    query = "";
    selected = 0;
    open = true;
  }

  function close() {
    open = false;
    switcher = null;
  }

  async function choose(entry: SwitcherEntry | undefined, newLeaf: boolean) {
    if (!entry) return;
    close();
    await tick(); // the modal restores focus to the editor before the workspace moves
    if (entry.create) {
      await createFromQuery(entry.label, newLeaf);
      return;
    }
    const file = services.vault.getFileByPath(entry.path);
    if (file) await services.workspace.openFile(file, { newLeaf });
  }

  async function createFromQuery(name: string, newLeaf: boolean) {
    // Same sanitizer + noclobber as create-on-click: never overwrites, rejects traversal and control chars.
    const file = await createNoteForLink(services, name, "");
    if (file) await services.workspace.openFile(file, { newLeaf });
  }

  async function createFromKeyboard(newLeaf: boolean) {
    const name = query.trim();
    if (!canCreate(name, notes)) return;
    close();
    await tick();
    await createFromQuery(name, newLeaf);
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.isComposing) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      selected = Math.min(items.length - 1, selected + 1);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      selected = Math.max(0, selected - 1);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (e.shiftKey) void createFromKeyboard(e.metaKey || e.ctrlKey);
      else void choose(items[selected], e.metaKey || e.ctrlKey);
    }
  }

  onMount(() => {
    const ref = uiBus.on("openSwitcher", show);
    return () => uiBus.offref(ref);
  });

  $effect(() => {
    void query;
    selected = 0;
  });

  $effect(() => {
    if (!open) return;
    void selected;
    void tick().then(() => document.querySelector('[data-testid="switcher-item"][aria-selected="true"]')?.scrollIntoView?.({ block: "nearest" }));
  });
</script>

{#if open}
  <Modal label="Quick switcher" onclose={close}>
    <input
      class="lattice-palette-input"
      data-autofocus
      data-testid="switcher-input"
      type="text"
      role="combobox"
      aria-expanded="true"
      aria-controls="lattice-switcher-list"
      aria-autocomplete="list"
      placeholder="Find or create a note..."
      bind:value={query}
      {onkeydown}
    />
    {#if items.length === 0}
      <div class="lattice-palette-empty">No notes</div>
    {:else}
      <ul class="lattice-palette-list" id="lattice-switcher-list" role="listbox" aria-label="Notes">
        {#each shown as item, i (item.key)}
          <!-- svelte-ignore a11y_click_events_have_key_events -->
          <li
            class="lattice-palette-item"
            data-testid="switcher-item"
            data-path={item.path}
            role="option"
            aria-selected={range.start + i === selected}
            onmousemove={() => (selected = range.start + i)}
            onclick={(e) => void choose(item, e.metaKey || e.ctrlKey)}
          >
            {#if item.create}
              <span class="lattice-palette-name">Create "{item.label}"</span>
            {:else}
              <span class="lattice-palette-name">
                {#if item.isAlias}<span class="lattice-switcher-alias"
                    >{#each item.nameSegments as seg, k (k)}{#if seg.match}<mark>{seg.text}</mark>{:else}{seg.text}{/if}{/each}</span
                  >
                  &rarr; {item.basename}{:else}{#each item.nameSegments as seg, k (k)}{#if seg.match}<mark>{seg.text}</mark>{:else}{seg.text}{/if}{/each}{/if}
              </span>
              {#if item.folder}
                <span class="lattice-switcher-path"
                  >{#each item.folderSegments as seg, k (k)}{#if seg.match}<mark>{seg.text}</mark>{:else}{seg.text}{/if}{/each}</span
                >
              {/if}
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </Modal>
{/if}
