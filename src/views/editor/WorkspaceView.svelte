<script lang="ts" module>
  import type { Workspace } from "../../app/Workspace";

  /** Close the active tab; Workspace.closeLeaf flushes a dirty buffer first. Plan 01-21 registers this as a command. */
  export async function closeActiveTab(workspace: Workspace): Promise<void> {
    const leaf = workspace.activeLeaf;
    if (leaf) await workspace.closeLeaf(leaf);
  }

  /** Activate the next (dir = 1) or previous (dir = -1) tab, wrapping around. */
  export function cycleTab(workspace: Workspace, dir: 1 | -1 = 1): void {
    const tabs = workspace.activeTabs;
    const n = tabs.children.length;
    if (n < 2) return;
    const from = tabs.activeIndex < 0 ? 0 : tabs.activeIndex;
    const next = tabs.children[(from + dir + n) % n];
    if (next) workspace.setActiveLeaf(next);
  }
</script>

<script lang="ts">
  import { onDestroy } from "svelte";
  import type { Services } from "../../app/services";
  import { useVersion } from "../../model/bridge.svelte";
  import SplitContainer from "./SplitContainer.svelte";

  let { services }: { services: Services } = $props();
  const workspace = $derived(services.workspace);
  // svelte-ignore state_referenced_locally
  const version = useVersion(services.workspace, ["active-leaf-change", "layout-change", "file-open"]);
  onDestroy(() => version.dispose());

  // Mod = Cmd on macOS (Ctrl-E/Ctrl-\ are editor keys there), Ctrl elsewhere.
  const isMac = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform);
  const mod = (e: KeyboardEvent) => (isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey) && !e.altKey;

  function onkeydown(e: KeyboardEvent) {
    // The global hotkey layer (plan 01-21) already ran and cancelled the event; do not run a command twice.
    if (e.defaultPrevented) return;
    if ((e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "w") {
      e.preventDefault();
      void closeActiveTab(workspace);
    } else if (mod(e) && !e.shiftKey && e.key.toLowerCase() === "e") {
      if (services.commands.executeCommandById("markdown:toggle-preview")) e.preventDefault();
    } else if (mod(e) && !e.shiftKey && e.code === "Backslash") {
      if (services.commands.executeCommandById("workspace:split-vertical")) e.preventDefault();
    } else if (mod(e) && e.shiftKey && e.code === "Backslash") {
      if (services.commands.executeCommandById("workspace:split-horizontal")) e.preventDefault();
    } else if (e.ctrlKey && e.key === "Tab") {
      e.preventDefault();
      cycleTab(workspace, e.shiftKey ? -1 : 1);
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="lattice-workspace" data-testid="workspace-view" {onkeydown}>
  <SplitContainer node={workspace.rootSplit} {services} version={version.current} />
</div>
