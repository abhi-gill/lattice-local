<script lang="ts">
  // Agent sidebar panel: hosts sub-tabs registered via registerAgentTab. Text only; read-only.
  import { onMount } from "svelte";
  import { uiBus } from "../app/ui-bus";
  import { isValidVaultPath } from "../model/Vault";
  import type { SidebarPanelProps } from "../views/sidebar/registry";
  import { getAgentStore } from "./store.svelte";
  import { getAgentTabs, listAgentSources } from "./tabs";

  let { services, state: kv }: SidebarPanelProps = $props();
  // svelte-ignore state_referenced_locally
  const { vault, workspace } = services;
  // svelte-ignore state_referenced_locally
  const store = getAgentStore(services);
  const tabs = getAgentTabs();
  const TAB_KEY = "ui:agent-tab";

  let activeId = $state<string | null>(null);
  const active = $derived(tabs.find((t) => t.id === activeId) ?? tabs[0] ?? null);

  function openPath(path: string, line?: number): void {
    if (!isValidVaultPath(path)) return;
    const file = vault.getFileByPath(path);
    if (!file) return;
    // Workspace.openFile takes a 0-based line (MarkdownView adds 1); callers pass 1-based lines.
    void workspace.openFile(file, line !== undefined ? { line: Math.max(line - 1, 0) } : {});
  }

  function select(id: string): void {
    activeId = id;
    void kv.set(TAB_KEY, id).catch(() => {});
  }

  function onKey(e: KeyboardEvent): void {
    if (!active || tabs.length === 0) return;
    const i = tabs.findIndex((t) => t.id === active.id);
    let n = i;
    if (e.key === "ArrowRight") n = (i + 1) % tabs.length;
    else if (e.key === "ArrowLeft") n = (i - 1 + tabs.length) % tabs.length;
    else if (e.key === "Home") n = 0;
    else if (e.key === "End") n = tabs.length - 1;
    else return;
    e.preventDefault();
    select(tabs[n].id);
    document.getElementById(`agent-tab-${tabs[n].id}`)?.focus();
  }

  onMount(() => {
    // "Agent: show board/jobs/lint" while the panel is already mounted.
    const ref = uiBus.on("openAgentPanel", (id?: unknown) => {
      if (typeof id === "string" && tabs.some((t) => t.id === id)) activeId = id;
    });
    for (const s of listAgentSources()) store.attach(s);
    store.start();
    void kv
      .get(TAB_KEY)
      .then((v) => {
        if (v && tabs.some((t) => t.id === v)) activeId = v;
      })
      .catch(() => {});
    return () => uiBus.offref(ref);
  });
</script>

<div class="lattice-agent-panel" data-testid="agent-panel">
  {#if tabs.length === 0}
    <p class="lattice-agent-empty">No agent views registered</p>
  {:else}
    <div class="lattice-agent-tabs" role="tablist" aria-label="Agent views" tabindex="-1" onkeydown={onKey}>
      {#each tabs as t (t.id)}
        <button
          type="button"
          role="tab"
          id="agent-tab-{t.id}"
          data-testid="agent-tab-{t.id}"
          aria-selected={active?.id === t.id}
          tabindex={active?.id === t.id ? 0 : -1}
          onclick={() => select(t.id)}>{t.title}</button
        >
      {/each}
    </div>
    {#if active}
      {@const Tab = active.component}
      <div class="lattice-agent-body" role="tabpanel" aria-labelledby="agent-tab-{active.id}">
        <Tab {services} {store} {openPath} />
      </div>
    {/if}
  {/if}
</div>

<style>
  .lattice-agent-panel {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }
  .lattice-agent-empty {
    padding: 8px 12px;
    opacity: 0.7;
  }
  .lattice-agent-tabs {
    display: flex;
    gap: 2px;
    padding: 4px 6px;
    border-bottom: 1px solid var(--background-modifier-border, #8883);
  }
  .lattice-agent-tabs button {
    background: none;
    border: 0;
    padding: 2px 8px;
    border-radius: 4px;
    color: inherit;
    cursor: pointer;
  }
  .lattice-agent-tabs button[aria-selected="true"] {
    background: var(--background-modifier-hover, #8882);
    font-weight: 600;
  }
  .lattice-agent-body {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }
</style>
