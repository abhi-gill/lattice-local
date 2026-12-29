<script lang="ts">
  import { onMount } from "svelte";

  let {
    message,
    confirmLabel,
    onconfirm,
    oncancel,
  }: { message: string; confirmLabel: string; onconfirm: () => void; oncancel: () => void } = $props();

  let confirmBtn: HTMLButtonElement;
  onMount(() => confirmBtn.focus());

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      oncancel();
    }
  }
</script>

<div class="lattice-dialog-backdrop">
  <div class="lattice-dialog" role="dialog" aria-modal="true" aria-label={message} tabindex="-1" {onkeydown}>
    <p>{message}</p>
    <div class="actions">
      <button type="button" onclick={oncancel}>Cancel</button>
      <button type="button" class="danger" bind:this={confirmBtn} onclick={onconfirm}>{confirmLabel}</button>
    </div>
  </div>
</div>
