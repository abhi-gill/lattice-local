<script lang="ts">
  let { reason }: { reason: string | null } = $props();
  const text = $derived(
    reason === "large file" ? "Large file: opened read-only" : `Read-only: ${reason ?? "this file cannot be edited safely"}`,
  );
</script>

<div class="lattice-banner readonly" role="status" data-testid="readonly-banner">{text}</div>
