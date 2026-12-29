<script lang="ts">
  import { onMount } from "svelte";

  import type { MenuItem } from "./tree-model";

  let { x, y, items, onclose }: { x: number; y: number; items: MenuItem[]; onclose: () => void } = $props();

  let menu: HTMLDivElement;

  onMount(() => {
    (menu.querySelector('[role="menuitem"]') as HTMLElement | null)?.focus();
    const away = (e: PointerEvent) => {
      if (!menu.contains(e.target as Node)) onclose();
    };
    window.addEventListener("pointerdown", away, true);
    return () => window.removeEventListener("pointerdown", away, true);
  });

  function onkeydown(e: KeyboardEvent) {
    const els = [...menu.querySelectorAll<HTMLElement>('[role="menuitem"]')];
    const i = els.indexOf(document.activeElement as HTMLElement);
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onclose();
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      els[(i + 1) % els.length]?.focus();
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      els[(i - 1 + els.length) % els.length]?.focus();
    }
  }
</script>

<div class="lattice-menu" role="menu" tabindex="-1" bind:this={menu} style:left="{x}px" style:top="{y}px" {onkeydown}>
  {#each items as item (item.label)}
    <button
      type="button"
      role="menuitem"
      class:danger={item.danger}
      onclick={() => {
        onclose();
        item.onselect();
      }}>{item.label}</button
    >
  {/each}
</div>
