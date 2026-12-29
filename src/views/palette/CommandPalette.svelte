<script lang="ts">
  // NAV-07: Obsidian-style command palette. Opens on uiBus "openPalette"; all text is interpolated (no raw HTML).
  import { onMount, tick } from "svelte";
  import type { Services } from "../../app/services";
  import { uiBus } from "../../app/ui-bus";
  import { getActiveEditor } from "../../app/active-editor";
  import Modal from "../Modal.svelte";
  import { createPalette, parseRecent, pushRecent, RECENT_KEY, visibleRange, type PaletteItem } from "./palette-model";

  let {
    services,
    state: kv,
  }: { services: Services; state: { get: (k: string) => Promise<string | null>; set: (k: string, v: string) => Promise<void> } } = $props();

  let open = $state(false);
  let query = $state("");
  let selected = $state(0);
  let recent = $state<string[]>([]);
  let palette = $state.raw<ReturnType<typeof createPalette> | null>(null);

  const items = $derived<PaletteItem[]>(palette ? palette.items(query) : []);
  const range = $derived(visibleRange(items.length, selected));
  const shown = $derived(items.slice(range.start, range.end));

  async function show() {
    if (open) return;
    try {
      recent = parseRecent(await kv.get(RECENT_KEY));
    } catch {
      recent = [];
    }
    palette = createPalette(services.commands, recent);
    query = "";
    selected = 0;
    open = true;
  }

  function close() {
    open = false;
    palette = null;
  }

  async function run(item: PaletteItem | undefined) {
    if (!item) return;
    recent = pushRecent(recent, item.id);
    void kv.set(RECENT_KEY, JSON.stringify(recent)).catch(() => undefined);
    close();
    await tick(); // the modal restores focus to the editor before the command runs
    services.commands.executeCommandById(item.id);
    setTimeout(() => {
      if (document.activeElement === document.body) getActiveEditor()?.focus();
    }, 0);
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
      void run(items[selected]);
    }
  }

  onMount(() => {
    const ref = uiBus.on("openPalette", () => void show());
    return () => uiBus.offref(ref);
  });

  $effect(() => {
    void query;
    selected = 0;
  });

  $effect(() => {
    if (!open) return;
    void selected;
    void tick().then(() => document.querySelector('[data-testid="palette-item"][aria-selected="true"]')?.scrollIntoView?.({ block: "nearest" }));
  });
</script>

{#if open}
  <Modal label="Command palette" onclose={close}>
    <input
      class="lattice-palette-input"
      data-autofocus
      data-testid="palette-input"
      type="text"
      role="combobox"
      aria-expanded="true"
      aria-controls="lattice-palette-list"
      aria-autocomplete="list"
      placeholder="Type a command..."
      bind:value={query}
      {onkeydown}
    />
    {#if items.length === 0}
      <div class="lattice-palette-empty">No matching commands</div>
    {:else}
      <ul class="lattice-palette-list" id="lattice-palette-list" role="listbox" aria-label="Commands">
        {#each shown as item, i (item.id)}
          <!-- svelte-ignore a11y_click_events_have_key_events -->
          <li
            class="lattice-palette-item"
            data-testid="palette-item"
            role="option"
            aria-selected={range.start + i === selected}
            onmousemove={() => (selected = range.start + i)}
            onclick={() => void run(item)}
          >
            <span class="lattice-palette-name"
              >{#each item.segments as seg, k (k)}{#if seg.match}<mark>{seg.text}</mark>{:else}{seg.text}{/if}{/each}</span
            >
            {#if item.hint}<span class="lattice-palette-hint">{item.hint}</span>{/if}
          </li>
        {/each}
      </ul>
    {/if}
  </Modal>
{/if}
