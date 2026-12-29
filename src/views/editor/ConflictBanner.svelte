<script lang="ts">
  import type { SaveController } from "../../editor/save";

  let { controller, path }: { controller: SaveController; path: string } = $props();
  let busy = $state(false);
  let failure = $state<string | null>(null);

  function copyPathFor(p: string): string {
    const slash = p.lastIndexOf("/");
    const dir = slash >= 0 ? p.slice(0, slash + 1) : "";
    const name = p.slice(slash + 1).replace(/\.md$/, "");
    return `${dir}${name} (conflict copy).md`;
  }

  async function run(action: () => Promise<unknown>) {
    if (busy) return;
    busy = true;
    failure = null;
    try {
      await action();
    } catch (e) {
      failure = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="lattice-banner conflict" role="alert" data-testid="conflict-banner">
  <span>This file changed on disk.</span>
  <button type="button" data-testid="conflict-reload" disabled={busy} onclick={() => run(() => controller.reloadFromDisk())}>
    Reload from disk
  </button>
  <button type="button" data-testid="conflict-keep" disabled={busy} onclick={() => run(() => controller.keepMine())}>
    Keep mine
  </button>
  <button
    type="button"
    data-testid="conflict-copy"
    disabled={busy}
    onclick={() => run(() => controller.saveAsCopy(copyPathFor(path)))}
  >
    Save as copy
  </button>
  {#if failure}<span data-testid="conflict-error">{failure}</span>{/if}
</div>
