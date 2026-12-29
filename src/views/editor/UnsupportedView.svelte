<script lang="ts">
  import type { UnsupportedViewModel } from "../../app/Workspace";

  let { view }: { view: UnsupportedViewModel } = $props();
</script>

<div class="lattice-unsupported" data-testid="unsupported-view">
  <p>This file type is not supported yet.</p>
  <p>{view.file.name}</p>
</div>
