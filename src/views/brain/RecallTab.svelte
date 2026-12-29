<script lang="ts">
  import type { BrainStore } from "./brain-store";
  import ReadTab from "./ReadTab.svelte";

  let { store }: { store: BrainStore } = $props();
</script>

<ReadTab kind="recall" {store} />
