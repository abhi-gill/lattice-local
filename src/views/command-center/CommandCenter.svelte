<script lang="ts">
  // Primary surface of the Lattice companion that runs BESIDE Obsidian: the brain command center
  // (Phase 4) plus the system dashboards (Phase 6). Notes are not edited here — openPath hands the
  // path to Obsidian via an obsidian:// deep link. Composes the existing, self-contained components
  // (BrainPanel + the registered Agent tabs) rather than reimplementing them.
  import { onMount } from "svelte";
  import type { Services } from "../../app/services";
  import type { StateKV } from "../explorer/tree-model";
  import { openExternal } from "../../ipc/external";
  import BrainPanel from "../brain/BrainPanel.svelte";
  import { getAgentStore } from "../../agent/store.svelte";
  import { getAgentTabs, listAgentSources } from "../../agent/tabs";

  let {
    services,
    vaultId,
    vaultName,
    state: kv,
  }: { services: Services; vaultId: string; vaultName: string; state: StateKV } = $props();

  // System dashboards: same wiring as ControlCenterModal (minus the Modal wrapper). The store is
  // fed the registered sources and kept fresh while this surface is mounted.
  // svelte-ignore state_referenced_locally
  const store = getAgentStore(services);
  const sections = getAgentTabs();

  onMount(() => {
    for (const s of listAgentSources()) store.attach(s);
    store.start();
  });

  // Open a note in Obsidian instead of an in-app editor. `path` is vault-relative. The agent tabs may
  // pass a line too; the obsidian:// open scheme has no stable line anchor, so only the path is used.
  // Rust re-validates the scheme allowlist before handing the URL to the OS handler.
  function openPath(path: string): void {
    if (!path) return;
    const url = `obsidian://open?vault=${encodeURIComponent(vaultName)}&file=${encodeURIComponent(path)}`;
    void openExternal(url).catch(() => undefined);
  }
</script>

<div class="lattice-command-center" data-testid="command-center">
  <header class="lattice-cc-chrome">
    <h1 class="lattice-cc-title">Brain Command Center</h1>
    <span class="lattice-cc-vault" title={vaultName}>beside Obsidian · {vaultName}</span>
  </header>

  <div class="lattice-cc-body">
    <section class="lattice-cc-brains" aria-label="Brain command center">
      <h2 class="lattice-cc-heading">Brains</h2>
      <div class="lattice-cc-brains-body">
        <BrainPanel {services} {vaultId} state={kv} />
      </div>
    </section>

    <section class="lattice-cc-dashboards" aria-label="System dashboards">
      <h2 class="lattice-cc-heading">Dashboards</h2>
      <div class="lattice-cc-dash-grid" data-testid="command-center-dashboards">
        {#each sections as t (t.id)}
          {@const Tab = t.component}
          <section class="lattice-cc-dash lattice-cc-dash-{t.id}" aria-label={t.title}>
            <h3>{t.title}</h3>
            <div class="lattice-cc-dash-body"><Tab {services} {store} {openPath} /></div>
          </section>
        {/each}
      </div>
    </section>
  </div>
</div>

<style>
  .lattice-command-center {
    display: flex;
    flex-direction: column;
    min-height: 0;
    flex: 1;
    overflow: hidden;
    background: var(--bg);
    color: var(--fg);
  }
  .lattice-cc-chrome {
    display: flex;
    align-items: baseline;
    gap: 10px;
    padding: 8px 12px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-side);
  }
  .lattice-cc-title {
    margin: 0;
    font-size: 1em;
    font-weight: 600;
  }
  .lattice-cc-vault {
    font-size: 0.8em;
    color: var(--fg-dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .lattice-cc-body {
    display: grid;
    grid-template-columns: minmax(280px, 360px) minmax(0, 1fr);
    gap: 10px;
    padding: 10px;
    min-height: 0;
    flex: 1;
    overflow: hidden;
  }
  .lattice-cc-brains,
  .lattice-cc-dashboards {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    border: 1px solid var(--border);
    border-radius: 6px;
    overflow: hidden;
  }
  .lattice-cc-heading {
    margin: 0;
    padding: 6px 10px;
    font-size: 0.85em;
    font-weight: 600;
    color: var(--fg-dim);
    border-bottom: 1px solid var(--border);
    background: var(--bg-side);
  }
  .lattice-cc-brains-body {
    min-height: 0;
    overflow: auto;
  }
  .lattice-cc-dash-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    grid-template-areas: "board board" "jobs lint";
    gap: 8px;
    padding: 8px;
    min-height: 0;
    overflow: auto;
  }
  .lattice-cc-dash {
    min-width: 0;
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 4px 8px;
  }
  .lattice-cc-dash h3 {
    margin: 4px 0;
    font-size: 0.95em;
  }
  .lattice-cc-dash-board {
    grid-area: board;
  }
  .lattice-cc-dash-jobs {
    grid-area: jobs;
  }
  .lattice-cc-dash-lint {
    grid-area: lint;
  }
  .lattice-cc-dash-body {
    max-height: 42vh;
    overflow: auto;
  }
  /* Narrow windows (companion docked thin beside Obsidian): stack the two panes and the dashboards. */
  @media (max-width: 860px) {
    .lattice-cc-body {
      grid-template-columns: minmax(0, 1fr);
      overflow: auto;
    }
    .lattice-cc-dash-grid {
      grid-template-columns: 1fr;
      grid-template-areas: "board" "jobs" "lint";
    }
  }
</style>
