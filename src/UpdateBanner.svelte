<script lang="ts">
  import { onMount } from "svelte";
  import { applyUpdate, onUpdateProgress, onUpdateState } from "./ipc";

  let { update }: { update: { version: string; notes: string | null } } = $props();

  let busy = $state(false);
  let percent = $state<number | null>(null);
  let stateText = $state("");
  let error = $state("");

  onMount(() => {
    let disposed = false;
    const unlistens: Array<() => void> = [];
    const keep = (p: Promise<() => void>) =>
      p
        .then((u) => (disposed ? u() : unlistens.push(u)))
        .catch(() => {
          // Not inside the Tauri shell; the banner still works without live events.
        });
    keep(
      onUpdateProgress((p) => {
        if (p.total) percent = Math.min(100, Math.round((p.chunk / p.total) * 100));
      }),
    );
    keep(
      onUpdateState((s) => {
        stateText = s.state;
      }),
    );
    return () => {
      disposed = true;
      for (const u of unlistens) u();
    };
  });

  async function apply() {
    busy = true;
    error = "";
    try {
      await applyUpdate();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
      busy = false;
    }
  }
</script>

<div data-testid="update-banner" role="status">
  <span>Lattice {update.version} is available.</span>
  {#if update.notes}<p>{update.notes}</p>{/if}
  <button type="button" data-testid="update-apply" disabled={busy} onclick={apply}>Update and restart</button>
  {#if percent !== null}<span>{percent}%</span>{/if}
  {#if stateText}<span>{stateText}</span>{/if}
  {#if error}<p role="alert">{error}</p>{/if}
</div>
