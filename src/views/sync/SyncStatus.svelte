<script lang="ts">
  // SYNC-01: live sync status. Two modes:
  //  - compact: a chrome indicator (phase dot + word) that opens the Sync settings panel on click;
  //  - full: provider, last sync, pushed/pulled/conflict counts, converged/syncing state + a "Sync now" button.
  // Driven entirely by the app-wide `sync:event` stream via the shared SyncStore. Provider names/endpoints
  // and conflict paths are untrusted — rendered as text only (L-09: no {@html}).
  import { onDestroy, onMount } from "svelte";
  import { uiBus } from "../../app/ui-bus";
  import { getSyncStore, type SyncPhase } from "./sync-store";

  let { compact = false }: { compact?: boolean } = $props();

  const store = getSyncStore();
  let rev = $state(0);
  const unsub = store.subscribe(() => rev++);
  onMount(() => void store.load());
  onDestroy(unsub);

  const PHASE_LABEL: Record<SyncPhase, string> = {
    idle: "Idle",
    syncing: "Syncing",
    conflict: "Conflicts",
    offline: "Offline",
    error: "Error",
  };

  const view = $derived.by(() => {
    void rev;
    const providerId = store.status?.provider_id ?? null;
    const provider = store.providers.find((p) => p.id === providerId) ?? null;
    return {
      phase: store.phase,
      converged: store.converged,
      progress: store.progress,
      provider,
      status: store.status,
      report: store.lastReport,
      error: store.error,
      running: store.status?.running ?? false,
    };
  });

  const stateLabel = $derived(view.converged && view.phase === "idle" ? "Converged" : PHASE_LABEL[view.phase]);

  function openSettings() {
    uiBus.trigger("openSyncSettings");
  }
</script>

{#if compact}
  <button
    type="button"
    class="lattice-sync-chip"
    data-testid="sync-indicator"
    data-phase={view.phase}
    title="Sync: {stateLabel}"
    onclick={openSettings}
  >
    <span class="dot" data-phase={view.phase} aria-hidden="true"></span>
    <span data-testid="sync-indicator-label">{stateLabel}</span>
  </button>
{:else}
  <section class="lattice-sync-status" data-testid="sync-status">
    <div class="row">
      <span class="dot" data-phase={view.phase} aria-hidden="true"></span>
      <strong data-testid="sync-status-state">{stateLabel}</strong>
      {#if view.progress}
        <span data-testid="sync-status-progress">{view.progress.done}/{view.progress.total}</span>
      {/if}
    </div>
    <dl>
      <div>
        <dt>Provider</dt>
        <dd data-testid="sync-status-provider">{view.provider ? `${view.provider.name} (${view.provider.kind})` : "None configured"}</dd>
      </div>
      <div>
        <dt>Last sync</dt>
        <dd data-testid="sync-status-last">{view.status?.last_sync ?? "Never"}</dd>
      </div>
      {#if view.report}
        <div>
          <dt>Last run</dt>
          <dd data-testid="sync-status-report">
            pushed {view.report.pushed}, pulled {view.report.pulled}, conflicts {view.report.conflicts}, deleted {view.report.deleted}
          </dd>
        </div>
      {/if}
      <div>
        <dt>Pending</dt>
        <dd data-testid="sync-status-pending">{view.status?.pending ?? 0}</dd>
      </div>
    </dl>
    {#if view.error}<p role="alert" data-testid="sync-status-error">{view.error}</p>{/if}
    <div class="actions">
      <button type="button" data-testid="sync-run" disabled={view.phase === "syncing"} onclick={() => void store.runSyncNow()}>
        {view.phase === "syncing" ? "Syncing…" : "Sync now"}
      </button>
      {#if view.running}
        <button type="button" data-testid="sync-pause" onclick={() => void store.pause()}>Pause auto-sync</button>
      {:else}
        <button type="button" data-testid="sync-start" onclick={() => void store.start()}>Start auto-sync</button>
      {/if}
    </div>
  </section>
{/if}

<style>
  .lattice-sync-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    background: none;
    border: none;
    cursor: pointer;
    font: inherit;
    color: inherit;
    padding: 2px 6px;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    display: inline-block;
    background: var(--text-muted, #888);
  }
  .dot[data-phase="idle"] {
    background: #3aa655;
  }
  .dot[data-phase="syncing"] {
    background: #3a7fd6;
  }
  .dot[data-phase="conflict"] {
    background: #d6a13a;
  }
  .dot[data-phase="offline"] {
    background: #888;
  }
  .dot[data-phase="error"] {
    background: #d64545;
  }
  .lattice-sync-status .row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 8px;
  }
  .lattice-sync-status dl {
    margin: 0 0 8px;
    display: grid;
    gap: 4px;
  }
  .lattice-sync-status dl div {
    display: flex;
    gap: 8px;
  }
  .lattice-sync-status dt {
    min-width: 90px;
    color: var(--text-muted, #888);
  }
  .lattice-sync-status dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .actions {
    display: flex;
    gap: 6px;
  }
</style>
