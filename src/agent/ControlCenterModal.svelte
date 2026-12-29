<script lang="ts">
  // Agent control center: Board, Jobs and Lint aggregated in one wide, read-only dialog. Opens on uiBus
  // "openAgentCenter". Reuses the registered Agent tab components (text only; no write controls).
  import { onMount } from "svelte";
  import type { Services } from "../app/services";
  import { uiBus } from "../app/ui-bus";
  import { isValidVaultPath } from "../model/Vault";
  import Modal from "../views/Modal.svelte";
  import { getAgentStore } from "./store.svelte";
  import { getAgentTabs, listAgentSources } from "./tabs";

  let { services }: { services: Services } = $props();
  // svelte-ignore state_referenced_locally
  const store = getAgentStore(services);
  let open = $state(false);
  const sections = $derived(open ? getAgentTabs() : []);

  function show() {
    if (open) return;
    for (const s of listAgentSources()) store.attach(s);
    store.start();
    open = true;
  }
  function close() {
    open = false;
  }
  function openPath(path: string, line?: number): void {
    if (!isValidVaultPath(path)) return;
    const file = services.vault.getFileByPath(path);
    if (!file) return;
    close();
    void services.workspace.openFile(file, line !== undefined ? { line: Math.max(line - 1, 0) } : {});
  }

  onMount(() => {
    const ref = uiBus.on("openAgentCenter", show);
    return () => uiBus.offref(ref);
  });
</script>

{#if open}
  <Modal label="Agent control center" onclose={close} class="lattice-agent-center">
    <div class="lattice-center" data-testid="agent-center">
      {#each sections as t (t.id)}
        {@const Tab = t.component}
        <section class="lattice-center-{t.id}" aria-label={t.title}>
          <h3>{t.title}</h3>
          <div class="lattice-center-body"><Tab {services} {store} {openPath} /></div>
        </section>
      {/each}
    </div>
  </Modal>
{/if}

<style>
  .lattice-center {
    display: grid;
    grid-template-columns: 1fr 1fr;
    grid-template-areas: "board board" "jobs lint";
    gap: 8px;
    width: min(1100px, 92vw);
    max-height: 85vh;
    overflow: auto;
  }
  .lattice-center section {
    min-width: 0;
    border: 1px solid var(--background-modifier-border, #8883);
    border-radius: 6px;
    padding: 4px 8px;
  }
  .lattice-center h3 {
    margin: 4px 0;
    font-size: 0.95em;
  }
  .lattice-center-board {
    grid-area: board;
  }
  .lattice-center-jobs {
    grid-area: jobs;
  }
  .lattice-center-lint {
    grid-area: lint;
  }
  .lattice-center-body {
    max-height: 40vh;
    overflow: auto;
  }
</style>
