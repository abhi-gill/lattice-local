<script lang="ts">
  let { ext = "" }: { ext?: string } = $props();
  const variant = $derived(ext === "md" || ext === "canvas" || ext === "base" ? ext : "other");
</script>

<svg class="lattice-icon" data-testid="file-icon" data-variant={variant} viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false">
  <path d="M3.5 1.5h6l3 3v9a1 1 0 0 1-1 1h-8a1 1 0 0 1-1-1v-11a1 1 0 0 1 1-1z" fill="none" stroke="currentColor" stroke-width="1.1" />
  {#if variant === "md"}
    <path d="M5 11V7.5l1.5 1.7L8 7.5V11M10 7.5V11m0 0-1-1m1 1 1-1" fill="none" stroke="currentColor" stroke-width="0.9" />
  {:else if variant === "canvas"}
    <rect x="5" y="6.5" width="2.4" height="2.4" fill="currentColor" /><rect x="8.6" y="9.2" width="2.4" height="2.4" fill="currentColor" />
  {:else if variant === "base"}
    <path d="M5 7h6M5 9h6M5 11h6" stroke="currentColor" stroke-width="0.9" />
  {/if}
</svg>
