<script lang="ts">
  // Reusable accessible modal: overlay + dialog, focus trap, Escape / backdrop close, focus restore.
  import { onMount, type Snippet } from "svelte";

  let {
    label,
    onclose,
    children,
    class: klass = "",
  }: { label: string; onclose: () => void; children: Snippet; class?: string } = $props();

  let dialog: HTMLDivElement;
  let previous: Element | null = null;

  const FOCUSABLE = 'a[href],button:not([disabled]),input:not([disabled]),select,textarea,[tabindex]:not([tabindex="-1"])';

  onMount(() => {
    previous = document.activeElement;
    const first = dialog.querySelector<HTMLElement>("[data-autofocus]") ?? dialog.querySelector<HTMLElement>(FOCUSABLE);
    (first ?? dialog).focus();
    return () => {
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus();
    };
  });

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onclose();
      return;
    }
    if (e.key !== "Tab") return;
    const items = [...dialog.querySelectorAll<HTMLElement>(FOCUSABLE)];
    if (items.length === 0) {
      e.preventDefault();
      dialog.focus();
      return;
    }
    const first = items[0]!;
    const last = items[items.length - 1]!;
    const active = document.activeElement;
    if (e.shiftKey && (active === first || active === dialog)) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && active === last) {
      e.preventDefault();
      first.focus();
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="lattice-modal-backdrop"
  data-testid="modal-backdrop"
  onmousedown={(e) => {
    if (e.target === e.currentTarget) onclose();
  }}
>
  <div class="lattice-modal {klass}" role="dialog" aria-modal="true" aria-label={label} tabindex="-1" bind:this={dialog} {onkeydown}>
    {@render children()}
  </div>
</div>
