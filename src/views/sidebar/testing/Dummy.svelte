<script lang="ts">
  // Test-only panel.
  import type { SidebarPanelProps } from "../registry";
  let { services }: SidebarPanelProps = $props();
</script>

<span data-has-services={services ? "1" : "0"}>panel:right</span>
