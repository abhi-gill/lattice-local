<script lang="ts">
  // Brains control center: every brain Lattice knows about — configured here, used by a fleet, or both
  // (joined by endpoint) — with the selected brain's control center on the right. Add/edit goes
  // through the existing BrainForm (credentials are write-only, kept in the macOS keychain).
  import { onDestroy, onMount } from "svelte";
  import { listBrainPresets, listBrains, onBrainHealth } from "../../ipc/brain";
  import type { BrainSummary, PresetSummary } from "../../ipc/brain-types";
  import { fleetCached, type FleetState } from "../../ipc/fleet";
  import BrainForm from "../brain/settings/BrainForm.svelte";
  import BrainControlCenter from "./BrainControlCenter.svelte";
  import { mergeBrains, normalizeEndpoint, type BrainEntry } from "./brains-model";

  let {
    focus = null,
    active = true,
  }: {
    /** Select this endpoint (bumped `seq` re-selects even if unchanged). */
    focus?: { endpoint: string; seq: number } | null;
    /** The view is visible — poll only then. */
    active?: boolean;
  } = $props();

  const FLEET_POLL_MS = 5000;

  let configured = $state<BrainSummary[]>([]);
  let presets = $state<PresetSummary[]>([]);
  let fleet = $state<FleetState | null>(null);
  let loadError = $state<string | null>(null);
  let selectedKey = $state<string | null>(null);
  let form = $state<{ brain: BrainSummary | null; initial: { name: string; endpoint: string } | null } | null>(null);
  let timer: ReturnType<typeof setInterval> | null = null;
  let unlistenHealth: (() => void) | null = null;
  let disposed = false;

  const entries = $derived(mergeBrains(configured, fleet));
  const visibleConfiguredCount = $derived(entries.filter((e) => e.configured !== null).length);
  const selected = $derived<BrainEntry | null>(entries.find((e) => e.key === selectedKey) ?? entries[0] ?? null);

  async function reloadConfigured(): Promise<void> {
    try {
      configured = await listBrains();
      loadError = null;
    } catch (e) {
      loadError = String(e);
    }
  }

  async function pollFleet(): Promise<void> {
    try {
      fleet = await fleetCached();
    } catch {
      // fleet bridge unavailable — brains configured here still show
    }
  }

  onMount(() => {
    void reloadConfigured();
    void pollFleet();
    listBrainPresets()
      .then((p) => (presets = p))
      .catch(() => undefined);
    void onBrainHealth((h) => {
      configured = configured.map((b) => (b.id === h.brainId ? { ...b, health: h.state } : b));
    })
      .then((u) => (disposed ? u() : (unlistenHealth = u)))
      .catch(() => undefined);
  });

  $effect(() => {
    if (active && !timer) {
      void pollFleet();
      void reloadConfigured();
      timer = setInterval(() => void pollFleet(), FLEET_POLL_MS);
    }
    if (!active && timer) {
      clearInterval(timer);
      timer = null;
    }
  });

  $effect(() => {
    if (focus) selectedKey = normalizeEndpoint(focus.endpoint);
  });

  onDestroy(() => {
    disposed = true;
    if (timer) clearInterval(timer);
    unlistenHealth?.();
  });

  function healthTone(e: BrainEntry): "ok" | "warn" | "bad" | "unknown" {
    const h = e.configured?.health;
    if (h === "connected") return "ok";
    if (h === "authRequired" || h === "connecting") return "warn";
    if (h === "offline" || h === "error") return "bad";
    if (e.fleets.length) return e.fleets.some((f) => f.reachable) ? "ok" : "bad";
    return "unknown";
  }

  function authLabel(e: BrainEntry): string {
    const b = e.configured;
    if (!b) return "not in Lattice";
    if (b.auth === "none") return "no auth";
    return b.hasCredential ? (b.auth === "oauth" ? "signed in" : "token in keychain") : "no credential";
  }

  function itemMeta(e: BrainEntry): string {
    const fleets = e.fleets.map((f) => f.fleet).join(", ");
    return fleets ? `${authLabel(e)} · ${fleets}` : authLabel(e);
  }

  function openAdd(e: BrainEntry): void {
    form = { brain: null, initial: { name: e.name, endpoint: e.endpoint } };
  }
  function openEdit(b: BrainSummary): void {
    form = { brain: b, initial: null };
  }
  function openNew(): void {
    form = { brain: null, initial: null };
  }
</script>

<div class="bv" data-testid="brains-view">
  <div class="bv-body">
    <aside class="bv-sidebar" aria-label="Brains">
      <div class="bv-side-head">
        <div class="bv-side-title-group">
          <h2 class="bv-title">Brains</h2>
          <span class="bv-sub">{entries.length} total · {visibleConfiguredCount} configured</span>
        </div>
        <button type="button" class="bv-btn" onclick={openNew} data-testid="brain-add">+ Add</button>
      </div>
      {#if loadError}<div class="bv-banner err">Couldn't load brains: {loadError}</div>{/if}

      <ul class="bv-list" aria-label="Brains">
        {#each entries as e (e.key)}
          <li>
            <button
              type="button"
              class="bv-item"
              class:sel={selected?.key === e.key}
              onclick={() => (selectedKey = e.key)}
              data-testid="brain-item"
              title={e.endpoint}
            >
              <span class="dot {healthTone(e)}"></span>
              <span class="bv-item-main">
                <span class="bv-item-name">{e.name}</span>
                <span class="bv-item-meta">{itemMeta(e)}</span>
              </span>
            </button>
          </li>
        {/each}
        {#if entries.length === 0}
          <li class="bv-empty">
            No brains yet. Add a local (localhost / stdio) or remote https brain, or they appear once a local herd points at one.
          </li>
        {/if}
      </ul>
    </aside>

    <section class="bv-detail">
      {#if selected}
        {#key selected.key}
          <BrainControlCenter
            entry={selected}
            onAdd={() => openAdd(selected)}
            onEdit={(b) => openEdit(b)}
            onChanged={reloadConfigured}
          />
        {/key}
      {:else}
        <p class="bv-empty">Select a brain.</p>
      {/if}
    </section>
  </div>
</div>

{#if form}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="bv-scrim" onclick={() => (form = null)}></div>
  <div class="bv-modal" role="dialog" aria-label={form.brain ? `Edit ${form.brain.name}` : "Add brain"}>
    <BrainForm
      brain={form.brain}
      initial={form.initial}
      {presets}
      onchanged={() => void reloadConfigured()}
      onclose={() => (form = null)}
    />
  </div>
{/if}

<style>
  .bv {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    background: var(--bg);
    color: var(--fg);
  }
  .bv-body {
    display: grid;
    grid-template-columns: minmax(210px, 248px) minmax(0, 1fr);
    flex: 1;
    min-height: 0;
  }
  .bv-sidebar {
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--bg-side);
    border-right: 1px solid var(--border);
  }
  .bv-side-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 12px 12px 10px;
    border-bottom: 1px solid var(--border);
  }
  .bv-side-title-group {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .bv-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }
  .bv-sub {
    font-size: 11px;
    color: var(--fg-dim);
  }
  .bv-btn {
    font: inherit;
    font-size: 12px;
    padding: 4px 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--panel-elev);
    color: var(--fg);
    cursor: pointer;
    flex: 0 0 auto;
  }
  .bv-btn:hover {
    border-color: var(--accent);
    color: var(--accent);
  }
  .bv-banner {
    padding: 6px 12px;
    font-size: 12px;
  }
  .bv-banner.err {
    color: var(--danger);
  }
  .bv-list {
    list-style: none;
    margin: 0;
    padding: 8px;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 3px;
    flex: 1;
  }
  .bv-item {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    padding: 8px 10px;
    border: 1px solid transparent;
    border-radius: 8px;
    background: none;
    color: var(--fg);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .bv-item:hover {
    background: var(--panel-elev);
  }
  .bv-item.sel {
    background: var(--panel-elev);
    border-color: var(--border);
    box-shadow: inset 2px 0 0 var(--accent);
  }
  .bv-item-main {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }
  .bv-item-name {
    font-weight: 600;
    font-size: 13px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .bv-item.sel .bv-item-name {
    color: var(--accent);
  }
  .bv-item-meta {
    font-size: 11px;
    color: var(--fg-dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .bv-detail {
    min-width: 0;
    min-height: 0;
    overflow: auto;
    background: var(--bg);
  }
  .bv-empty {
    color: var(--fg-dim);
    font-size: 12.5px;
    padding: 16px;
  }
  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    flex: 0 0 auto;
    background: var(--fg-dim);
  }
  .dot.ok {
    background: var(--ok);
  }
  .dot.warn {
    background: var(--warn);
  }
  .dot.bad {
    background: var(--danger);
  }
  .bv-scrim {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.5);
    z-index: 50;
  }
  .bv-modal {
    position: fixed;
    top: 8vh;
    left: 50%;
    transform: translateX(-50%);
    width: min(560px, 92vw);
    max-height: 84vh;
    overflow: auto;
    background: var(--bg);
    color: var(--fg);
    border: 1px solid var(--border);
    border-radius: 10px;
    box-shadow: 0 16px 48px rgba(0, 0, 0, 0.45);
    z-index: 51;
    padding: 14px;
  }
  @media (max-width: 780px) {
    .bv-body {
      grid-template-columns: minmax(0, 1fr);
    }
    .bv-sidebar {
      border-right: 0;
      border-bottom: 1px solid var(--border);
      max-height: 30vh;
    }
  }
</style>
