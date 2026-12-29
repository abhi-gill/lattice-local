<script lang="ts">
  // One sidebar: a tab strip over the panels registered for `side`. Active tab persists in the app KV.
  import { onMount, tick } from "svelte";
  import { uiBus } from "../../app/ui-bus";
  import { getSidebarViews, type SidebarSide } from "./registry";
  import type { Services } from "../../app/services";
  import type { StateKV } from "../explorer/tree-model";

  let { side, services, vaultId, state: kv }: { side: SidebarSide; services: Services; vaultId: string; state: StateKV } =
    $props();

  const views = $derived(getSidebarViews(side));
  let chosen = $state<string | null>(null);
  const active = $derived(views.find((v) => v.id === chosen) ?? views[0] ?? null);

  onMount(() => {
    void kv
      .get(`ui:sidebar-active:${side}`)
      .then((id) => {
        if (id && getSidebarViews(side).some((v) => v.id === id)) chosen = id;
      })
      .catch(() => undefined);
  });

  // Mod+Shift+F: reveal the Search panel (left sidebar) and focus its input.
  onMount(() => {
    if (side !== "left") return;
    const ref = uiBus.on("openSearch", () => {
      if (!getSidebarViews(side).some((v) => v.id === "search")) return;
      select("search");
      void tick().then(() => setTimeout(() => document.querySelector<HTMLInputElement>('[data-testid="search-input"]')?.focus(), 0));
    });
    return () => uiBus.offref(ref);
  });

  // bookmarks:open reveals the Bookmarks panel.
  onMount(() => {
    if (side !== "left") return;
    const ref = uiBus.on("openBookmarks", () => {
      if (getSidebarViews(side).some((v) => v.id === "bookmarks")) select("bookmarks");
    });
    return () => uiBus.offref(ref);
  });

  // brain:search reveals the Brain panel (right sidebar); the panel then focuses its search input.
  onMount(() => {
    if (side !== "right") return;
    const ref = uiBus.on("openBrainSearch", () => {
      if (getSidebarViews(side).some((v) => v.id === "brain")) select("brain");
    });
    return () => uiBus.offref(ref);
  });

  // Agent: show board/jobs/lint (and the control center's neighbours) reveal the Agent panel.
  onMount(() => {
    if (side !== "right") return;
    const ref = uiBus.on("openAgentPanel", () => {
      if (getSidebarViews(side).some((v) => v.id === "agent")) select("agent");
    });
    return () => uiBus.offref(ref);
  });

  function select(id: string) {
    chosen = id;
    void kv.set(`ui:sidebar-active:${side}`, id).catch(() => undefined);
  }

  function tabKey(e: KeyboardEvent) {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    const i = views.findIndex((v) => v.id === active?.id);
    const next = views[(i + (e.key === "ArrowRight" ? 1 : -1) + views.length) % views.length];
    if (!next) return;
    select(next.id);
    queueMicrotask(() => document.getElementById(`sidebar-tab-${side}-${next.id}`)?.focus());
  }
</script>

<div class="lattice-sidebar-host" data-side={side}>
  {#if views.length > 0}
    <div class="lattice-sidebar-tabs" role="tablist" aria-label="{side} sidebar" tabindex="-1" onkeydown={tabKey}>
      {#each views as v (v.id)}
        <button
          type="button"
          role="tab"
          id="sidebar-tab-{side}-{v.id}"
          aria-selected={active?.id === v.id}
          aria-controls="sidebar-panel-{side}"
          tabindex={active?.id === v.id ? 0 : -1}
          class:active={active?.id === v.id}
          onclick={() => select(v.id)}>{v.title}</button
        >
      {/each}
    </div>
    {#if active}
      {@const Panel = active.component}
      <div class="lattice-sidebar-panel" role="tabpanel" id="sidebar-panel-{side}" aria-labelledby="sidebar-tab-{side}-{active.id}">
        {#key active.id}
          <Panel {services} {vaultId} state={kv} />
        {/key}
      </div>
    {/if}
  {/if}
</div>
