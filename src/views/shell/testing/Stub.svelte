<script lang="ts">
  let { label = "stub" }: { label?: string; [key: string]: unknown } = $props();
</script>

<div data-testid="stub-{label}"></div>
