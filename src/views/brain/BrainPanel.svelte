<script lang="ts">
  // Brain sidebar panel. Brain names, endpoints, tool names and descriptions are untrusted: text nodes only (D-15).
  import { onDestroy, onMount, tick } from "svelte";
  import { uiBus } from "../../app/ui-bus";
  import { clearBrainCredential, connectBrain, disconnectBrain } from "../../ipc/brain";
  import type { Health } from "../../ipc/brain-types";
  import type { SidebarPanelProps } from "../sidebar/registry";
  import { authPhaseText, displayEndpoint, healthExplanation, slotAvailability } from "./brain-model";
  import { createBrainStore } from "./brain-store";
  import PagesTab from "./PagesTab.svelte";
  import { canListPages } from "./pages-model";
  import QueueTab from "./QueueTab.svelte";
  import RecallTab from "./RecallTab.svelte";
  import SearchTab from "./SearchTab.svelte";
  import SkillsTab from "./SkillsTab.svelte";
  import StatusChip from "./StatusChip.svelte";

  let { vaultId, state: kv }: SidebarPanelProps = $props();
  // svelte-ignore state_referenced_locally
  const store = createBrainStore(kv, vaultId);

  let rev = $state(0);
  let loaded = $state(false);
  let reconnectError = $state<string | null>(null);
  let queuePending = $state(0);
  const unsub = store.subscribe(() => rev++);
  onMount(() => {
    void store.load().then(() => (loaded = true));
    // The connectors modal and palette commands change brains / the active brain outside this panel.
    const ref = uiBus.on("brainsChanged", () => void store.sync().catch(() => undefined));
    // "Brain: search" reveals this panel (sidebar) and then asks for the Search tab with its input focused.
    const searchRef = uiBus.on("openBrainSearch", () => {
      subTab = "search";
      void tick().then(() => setTimeout(() => document.querySelector<HTMLInputElement>('[data-testid="brain-search-input"]')?.focus(), 0));
    });
    return () => {
      uiBus.offref(ref);
      uiBus.offref(searchRef);
    };
  });
  onDestroy(() => {
    unsub();
    store.dispose();
  });

  const view = $derived.by(() => {
    void rev;
    const active = store.brains.find((b) => b.id === store.activeId) ?? null;
    const health: Health = active ? (store.health[active.id] ?? active.health) : "disconnected";
    return {
      brains: store.brains,
      active,
      health,
      caps: active ? (store.caps[active.id] ?? null) : null,
      scope: store.scope,
      phase: active ? store.authPhase[active.id] : undefined,
      healthOf: (id: string): Health => store.health[id] ?? "disconnected",
    };
  });
  const avail = $derived(slotAvailability(view.caps));
  const slotRows = $derived([
    { key: "search", label: "Search", on: avail.search },
    { key: "recall", label: "Recall", on: avail.recall },
    { key: "pages", label: "Pages", on: avail.pages },
    { key: "skills", label: "Skills", on: avail.skills },
    { key: "remember", label: "Remember", on: avail.remember },
  ]);
  // Sub-tabs exist only for slots the active brain exposes; the rest stay listed above as "not exposed".
  type SubTab = "search" | "recall" | "pages" | "skills" | "queue";
  let subTab = $state<SubTab>("search");
  const subTabs = $derived(
    [
      { key: "search" as const, label: "Search", on: avail.search },
      { key: "recall" as const, label: "Recall", on: avail.recall },
      { key: "pages" as const, label: "Pages", on: canListPages(view.caps) },
      { key: "skills" as const, label: "Skills", on: avail.skills },
      // The outbox exists for every brain regardless of which read slots it exposes.
      { key: "queue" as const, label: queuePending > 0 ? `Queue (${queuePending})` : "Queue", on: true },
    ].filter((t) => t.on),
  );
  const shownTab = $derived(subTabs.some((t) => t.key === subTab) ? subTab : (subTabs[0]?.key ?? null));
  const needsAttention = $derived(healthExplanation(view.health));
  // An OAuth brain offers Sign in when it needs auth, or after a sign-out left it without a credential.
  const oauthNeedsSignIn = $derived(
    view.active?.auth === "oauth" && (view.health === "authRequired" || (view.health !== "connected" && !view.active.hasCredential)),
  );

  function onSwitch(e: Event) {
    store.setActive((e.currentTarget as HTMLSelectElement).value);
  }

  function setMode(mode: "one" | "selected") {
    store.setScope(mode);
  }

  function toggleSelected(id: string, checked: boolean) {
    const rest = store.scope.ids.filter((x) => x !== id);
    store.setScope("selected", checked ? [...rest, id] : rest);
  }

  async function reconnect() {
    // Resolve the target at click time; a later switch must not redirect this call.
    const target = store.captureTarget();
    if (!target) return;
    reconnectError = null;
    try {
      await connectBrain(target.brainId);
    } catch {
      reconnectError = `Could not reconnect ${target.brainName}.`;
    }
  }

  async function signIn() {
    // Resolve the target at click time; a later switch must not redirect this call.
    const target = store.captureTarget();
    if (!target) return;
    reconnectError = null;
    try {
      await store.beginSignIn(target.brainId);
    } catch {
      reconnectError = `Could not start sign-in for ${target.brainName}.`;
    }
  }

  async function signOut() {
    const target = store.captureTarget();
    if (!target) return;
    try {
      await clearBrainCredential(target.brainId);
      await disconnectBrain(target.brainId);
      await store.sync();
    } catch {
      reconnectError = `Could not sign out of ${target.brainName}.`;
    }
  }

  async function cancelSignIn() {
    const target = store.captureTarget();
    if (target) await store.cancelSignIn(target.brainId).catch(() => undefined);
  }

  const openConnectors = () => uiBus.trigger("openConnectors");
</script>

<div class="lattice-brain-panel" data-testid="brain-panel">
  {#if !loaded}
    <p class="lattice-links-empty">Loading brains</p>
  {:else if view.brains.length === 0}
    <p class="lattice-links-empty" data-testid="brain-empty">No brains configured</p>
    <button type="button" data-testid="brain-add" onclick={openConnectors}>Add brain</button>
  {:else}
    <div class="lattice-brain-head">
      <select aria-label="Active brain" data-testid="brain-switcher" value={store.activeId ?? ""} onchange={onSwitch}>
        {#each view.brains as b (b.id)}
          <option value={b.id} selected={b.id === view.active?.id}>{b.name}</option>
        {/each}
      </select>
      <button type="button" data-testid="brain-manage" onclick={openConnectors}>Manage brains</button>
    </div>

    <div aria-live="polite" class="lattice-brain-status">
      <StatusChip health={view.health} />
    </div>
    {#if view.active}
      <p class="lattice-brain-endpoint" data-testid="brain-endpoint">{displayEndpoint(view.active.endpoint)}</p>
    {/if}
    {#if needsAttention || oauthNeedsSignIn}
      {#if needsAttention}<p class="lattice-brain-note" data-testid="brain-note">{needsAttention}</p>{/if}
      {#if oauthNeedsSignIn}
        {#if view.phase === "started" || view.phase === "waiting"}
          <button type="button" data-testid="brain-cancel-signin" onclick={() => void cancelSignIn()}>Cancel</button>
        {:else}
          <button type="button" data-testid="brain-signin" onclick={() => void signIn()}>Sign in</button>
        {/if}
      {:else}
        <button type="button" data-testid="brain-reconnect" onclick={() => void reconnect()}>Reconnect</button>
      {/if}
      {#if reconnectError}<p class="lattice-brain-note" role="alert">{reconnectError}</p>{/if}
    {:else if view.active?.auth === "oauth" && view.health === "connected"}
      <button type="button" data-testid="brain-signout" onclick={() => void signOut()}>Sign out</button>
    {/if}
    {#if view.phase}<p class="lattice-brain-note" aria-live="polite" data-testid="brain-auth-phase">{authPhaseText(view.phase)}</p>{/if}

    <fieldset class="lattice-brain-scope" aria-label="Search scope" data-testid="brain-scope">
      <legend>Search scope</legend>
      <label><input type="radio" name="brain-scope-{vaultId}" checked={view.scope.mode === "one"} onchange={() => setMode("one")} data-testid="brain-scope-one" /> This brain</label>
      <label><input type="radio" name="brain-scope-{vaultId}" checked={view.scope.mode === "selected"} onchange={() => setMode("selected")} data-testid="brain-scope-selected" /> Selected brains</label>
      {#if view.scope.mode === "selected"}
        <ul class="lattice-links-list" data-testid="brain-scope-list">
          {#each view.brains as b (b.id)}
            <li>
              <label>
                <input type="checkbox" checked={view.scope.ids.includes(b.id)} onchange={(e) => toggleSelected(b.id, e.currentTarget.checked)} data-testid="brain-scope-brain" />
                {b.name}
                <StatusChip health={view.healthOf(b.id)} testid="brain-scope-health" />
              </label>
            </li>
          {/each}
        </ul>
      {/if}
    </fieldset>

    <ul class="lattice-links-list lattice-brain-slots" data-testid="brain-slots">
      {#each slotRows as s (s.key)}
        <li data-slot={s.key} data-available={s.on}>
          {s.label}{#if !s.on}: not exposed by this brain{/if}
        </li>
      {/each}
    </ul>

    {#if subTabs.length > 0}
      <div role="tablist" aria-label="Brain views" class="lattice-brain-subtabs" data-testid="brain-subtabs">
        {#each subTabs as t (t.key)}
          <button type="button" role="tab" aria-selected={shownTab === t.key} data-testid="brain-subtab-{t.key}" onclick={() => (subTab = t.key)}>{t.label}</button>
        {/each}
      </div>
    {/if}
    <!-- Always mounted (only hidden): switching the active brain or tab must not tear down a running search. -->
    <div role="tabpanel" hidden={shownTab !== "search"}><SearchTab {store} /></div>
    <div role="tabpanel" hidden={shownTab !== "recall"}><RecallTab {store} /></div>
    <div role="tabpanel" hidden={shownTab !== "queue"}><QueueTab {store} oncount={(n) => (queuePending = n)} /></div>
    <!-- Pages and Skills load on demand and restart (keyed) when the active brain changes. -->
    {#if shownTab === "pages"}
      {#key view.active?.id}<div role="tabpanel"><PagesTab {store} /></div>{/key}
    {:else if shownTab === "skills"}
      {#key view.active?.id}<div role="tabpanel"><SkillsTab {store} /></div>{/key}
    {/if}

    <h4>Tools</h4>
    {#if view.caps && view.caps.tools.length > 0}
      <ul class="lattice-links-list" data-testid="brain-tools">
        {#each view.caps.tools as t (t.name)}
          <li data-testid="brain-tool" title={t.description ?? ""}>{t.name}</li>
        {/each}
      </ul>
    {:else}
      <p class="lattice-links-empty">No tools discovered</p>
    {/if}
  {/if}
</div>

<style>
  .lattice-brain-panel {
    padding: 6px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .lattice-brain-head {
    display: flex;
    gap: 4px;
  }
  .lattice-brain-head select {
    flex: 1;
    min-width: 0;
  }
  .lattice-brain-endpoint,
  .lattice-brain-note {
    margin: 0;
    font-size: 0.8em;
    opacity: 0.75;
    overflow-wrap: anywhere;
  }
  .lattice-brain-scope {
    border: 1px solid transparent;
    padding: 0;
    display: flex;
    flex-direction: column;
    font-size: 0.85em;
  }
  .lattice-brain-slots {
    font-size: 0.85em;
  }
  .lattice-brain-slots [data-available="false"] {
    opacity: 0.6;
  }
  .lattice-brain-subtabs {
    display: flex;
    gap: 4px;
  }
  .lattice-brain-subtabs [aria-selected="true"] {
    font-weight: 600;
    text-decoration: underline;
  }
  h4 {
    margin: 4px 0 0;
    font-size: 0.85em;
  }
</style>
