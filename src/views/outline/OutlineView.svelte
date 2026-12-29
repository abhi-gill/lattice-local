<script lang="ts">
  // NAV-09: live outline of the active note's headings. All text is interpolated (no raw HTML).
  import { onMount } from "svelte";
  import type { EditorView } from "@codemirror/view";
  import type { SidebarPanelProps } from "../sidebar/registry";
  import { createOutlineTracker, jumpToHeading, type OutlineItem } from "./outline";
  
  let {}: SidebarPanelProps = $props();
  let items = $state.raw<OutlineItem[]>([]);
  let view = $state.raw<EditorView | null>(null);
  let focused = $state(0);
  const minLevel = $derived(items.length ? Math.min(...items.map((i) => i.level)) : 1);

  onMount(() =>
    createOutlineTracker((s) => {
      view = s.view;
      items = s.items;
      focused = Math.min(focused, Math.max(0, s.items.length - 1));
    }),
  );

  function go(item: OutlineItem) {
    if (view) jumpToHeading(view, item);
  }

  function key(e: KeyboardEvent) {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const next = Math.min(items.length - 1, Math.max(0, focused + (e.key === "ArrowDown" ? 1 : -1)));
    focused = next;
    queueMicrotask(() => document.getElementById(`outline-item-${next}`)?.focus());
  }
</script>

<div class="lattice-links-panel" data-testid="outline-panel">
  {#if !view}
    <p class="lattice-links-empty">No note open</p>
  {:else if items.length === 0}
    <p class="lattice-links-empty">No headings</p>
  {:else}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <ul class="lattice-links-list" onkeydown={key}>
      {#each items as item, i (item.from)}
        <li style:padding-left="{(item.level - minLevel) * 14 + 8}px">
          <button
            type="button"
            class="lattice-outline-item"
            id="outline-item-{i}"
            data-level={item.level}
            data-line={item.line}
            tabindex={i === focused ? 0 : -1}
            onfocus={() => (focused = i)}
            onclick={() => go(item)}>{item.text}</button
          >
        </li>
      {/each}
    </ul>
  {/if}
</div>
