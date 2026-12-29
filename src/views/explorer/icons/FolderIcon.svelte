<script lang="ts">
  let { open = false }: { open?: boolean } = $props();
</script>

<svg class="lattice-icon" data-testid="folder-icon" data-open={open} viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false">
  {#if open}
    <path d="M1.5 4.5a1 1 0 0 1 1-1h3.2l1.3 1.5h6.5a1 1 0 0 1 1 1V6H3.6a1 1 0 0 0-.96.72L1.5 11.5z" fill="currentColor" opacity="0.55" />
    <path d="M3.6 6.5h10.9a.7.7 0 0 1 .67.9l-1.3 4.6a1 1 0 0 1-.96.73H2.5a1 1 0 0 1-.96-1.27L2.9 7.2a1 1 0 0 1 .7-.7z" fill="currentColor" />
  {:else}
    <path d="M1.5 3.5a1 1 0 0 1 1-1h3.2l1.3 1.5h6.5a1 1 0 0 1 1 1v7.5a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z" fill="currentColor" />
  {/if}
</svg>
