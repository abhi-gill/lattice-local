<script lang="ts">
  // Primary surface: the local-first Fleet Control Center. The Rust fleet bridge reads local Herdr
  // herds under `$HOME/herd-*` and probes each herd's brain (local loopback HTTP or remote HTTPS) on
  // a background thread; this view only reads that cache (instant).
  import { onMount, onDestroy } from "svelte";
  import { uiBusy } from "../shell/ui-busy.svelte";
  import Notifications from "./Notifications.svelte";
  import EventCoverage from "./EventCoverage.svelte";
  import LocalHerdCreate from "./LocalHerdCreate.svelte";
  import AgentTerminal from "./AgentTerminal.svelte";
  import {
    fleetCached,
    fleetRefreshNow,
    herdAgentView,
    herdAgentExplain,
    herdOpenInWarp,
    fleetOpenInWarp,
    localHerdAction,
    localHerdBrainSet,
    localHerdInboxRead,
    localHerdInboxSet,
    type FleetSnapshot,
    type FleetState,
    type InboxDescriptor,
    type LocalHerdAction,
  } from "../../ipc/fleet";
  import { listBrains } from "../../ipc/brain";
  import type { BrainSummary } from "../../ipc/brain-types";
  import { isLocalEndpoint, normalizeEndpoint } from "../brains/brains-model";

  let {
    onOpenBrain = null,
    onOpenInbox = null,
  }: {
    onOpenBrain?: ((endpoint: string) => void) | null;
    onOpenInbox?: ((herd: string, inboxId?: string | null) => void) | null;
  } = $props();

  const POLL_MS = 2000;

  let st = $state<FleetState | null>(null);
  let ipcError = $state<string | null>(null);
  let now = $state(Date.now());
  let timer: ReturnType<typeof setInterval> | null = null;
  let showAlerts = $state(false);
  let showCreate = $state(false);

  // Agent drill-down (herdr agent read / explain / embedded terminal).
  let drill = $state<{ fleet: string; agent: string; title: string; local: boolean } | null>(null);
  let drillText = $state("");
  let drillLoading = $state(false);
  let drillMode = $state<"read" | "explain" | "terminal">("read");
  let drawerExpanded = $state(false);

  // Drawer width: drag the left edge; clamped to [DRAWER_MIN, 80% of the window leaving room for .fcc-main]; remembered locally.
  const DRAWER_KEY = "lattice:fleet:drawer-w";
  const DRAWER_MIN = 360;
  const MAIN_MIN = 260;
  const drawerMax = (): number => Math.max(DRAWER_MIN, Math.min(Math.floor(window.innerWidth * 0.8), window.innerWidth - MAIN_MIN));
  const clampDrawer = (w: number): number => Math.min(drawerMax(), Math.max(DRAWER_MIN, Math.round(w)));
  function loadDrawerW(): number {
    try {
      const v = Number(localStorage.getItem(DRAWER_KEY));
      if (Number.isFinite(v) && v > 0) return Math.max(DRAWER_MIN, Math.round(v));
    } catch {
      // storage unavailable — use the default
    }
    return 620;
  }
  let winW = $state(window.innerWidth);
  let drawerPref = $state(loadDrawerW());
  const drawerW = $derived(
    Math.min(Math.max(DRAWER_MIN, Math.min(Math.floor(winW * 0.8), winW - MAIN_MIN)), Math.max(DRAWER_MIN, drawerPref)),
  );
  function saveDrawerW(): void {
    try {
      localStorage.setItem(DRAWER_KEY, String(drawerPref));
    } catch {
      // ignore
    }
  }
  function startDrawerResize(e: PointerEvent): void {
    const handle = e.currentTarget as HTMLElement;
    try {
      handle.setPointerCapture(e.pointerId);
    } catch {
      // synthetic / already-released pointer — dragging still works via the listeners
    }
    const move = (ev: PointerEvent): void => {
      drawerPref = clampDrawer(window.innerWidth - ev.clientX);
    };
    const up = (): void => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      handle.removeEventListener("pointercancel", up);
      saveDrawerW();
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
    handle.addEventListener("pointercancel", up);
  }
  function drawerResizeKey(e: KeyboardEvent): void {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    drawerPref = clampDrawer(drawerW + (e.key === "ArrowLeft" ? 24 : -24));
    saveDrawerW();
  }
  function onWindowResize(): void {
    winW = window.innerWidth;
  }

  // A call the IPC/isolation layer drops never settles — fail visibly instead of spinning forever.
  function withTimeout<T>(p: Promise<T>, ms: number, what: string): Promise<T> {
    return new Promise<T>((resolve, reject) => {
      const t = setTimeout(() => reject(new Error(`${what} did not answer within ${ms / 1000}s`)), ms);
      p.then(
        (v) => {
          clearTimeout(t);
          resolve(v);
        },
        (e: unknown) => {
          clearTimeout(t);
          reject(e instanceof Error ? e : new Error(String(e)));
        },
      );
    });
  }

  async function poll(): Promise<void> {
    now = Date.now();
    try {
      st = await withTimeout(fleetCached(), 5000, "fleet_cached");
      ipcError = null;
      settleManualRefresh();
    } catch (e) {
      ipcError = String(e);
    }
  }

  // A user-requested refresh is "loading" until the bridge reports a read that finished after the
  // click (or fails / 30s safety timeout). Background polls deliberately don't count.
  let manualRefreshSince = $state<number | null>(null);
  async function refreshNow(): Promise<void> {
    manualRefreshSince = Date.now();
    try {
      await fleetRefreshNow();
    } catch (e) {
      ipcError = String(e);
      manualRefreshSince = null;
    }
    void poll();
  }
  function settleManualRefresh(): void {
    if (manualRefreshSince === null || !st) return;
    const done = st.updatedAtMs >= manualRefreshSince || (!st.refreshing && st.lastError !== null);
    if (done || Date.now() - manualRefreshSince > 30000) manualRefreshSince = null;
  }

  onMount(() => {
    void poll();
    timer = setInterval(() => void poll(), POLL_MS);
    window.addEventListener("resize", onWindowResize);
  });
  onDestroy(() => {
    if (timer) clearInterval(timer);
    window.removeEventListener("resize", onWindowResize);
  });

  function statusClass(s: string): string {
    const k = s.toLowerCase();
    return ["working", "blocked", "idle", "done"].includes(k) ? k : "unknown";
  }

  function project(cwd: string): string {
    if (!cwd) return "";
    const parts = cwd.split("/").filter(Boolean);
    return parts[parts.length - 1] ?? "";
  }

  function agentSummary(f: FleetSnapshot): string {
    if (!f.serviceActive) return "server down";
    const by: Record<string, number> = {};
    for (const a of f.agents) by[a.status] = (by[a.status] ?? 0) + 1;
    const order = ["working", "blocked", "idle", "done"];
    const parts = order.filter((k) => by[k]).map((k) => `${by[k]} ${k}`);
    return parts.length ? parts.join(" · ") : `${f.agents.length} agents`;
  }

  function ago(ms: number): string {
    const s = Math.max(0, Math.round((now - ms) / 1000));
    if (s < 60) return `${s}s ago`;
    return `${Math.round(s / 60)}m ago`;
  }

  async function openDrill(fleet: string, agent: string, title: string, local = false): Promise<void> {
    drill = { fleet, agent, title, local };
    drillMode = "read";
    await loadDrill();
  }

  async function loadDrill(): Promise<void> {
    if (!drill) return;
    const d = drill;
    drillLoading = true;
    drillText = "";
    try {
      const mode = drillMode === "explain" ? "explain" : "read";
      const call = mode === "read" ? herdAgentView(d.fleet, d.agent, 60) : herdAgentExplain(d.fleet, d.agent);
      const text = await withTimeout(call, 20000, `herdr agent ${mode}`);
      if (drill === d) drillText = text;
    } catch (e) {
      if (drill === d) drillText = String(e);
    } finally {
      if (drill === d) drillLoading = false;
    }
  }

  // Whole-herd Warp tab, per fleet: in-flight flag + last result message.
  let herdOpening = $state<Record<string, boolean>>({});
  let herdMsg = $state<Record<string, string>>({});
  async function openHerdInWarp(fleet: string): Promise<void> {
    herdOpening[fleet] = true;
    herdMsg[fleet] = "opening Warp…";
    try {
      const n = await withTimeout(fleetOpenInWarp(fleet), 8000, "Open herd in Warp");
      herdMsg[fleet] = `opened ${n} agent${n === 1 ? "" : "s"} as “${fleet.toUpperCase()} HERD”`;
    } catch (e) {
      herdMsg[fleet] = String(e);
    } finally {
      herdOpening[fleet] = false;
    }
  }

  // Local herd lifecycle actions (Start / Team up / Stop).
  let localActionBusy = $state<Record<string, boolean>>({});
  let localActionMsg = $state<Record<string, string>>({});
  async function runLocalAction(fleet: string, action: LocalHerdAction): Promise<void> {
    localActionBusy[fleet] = true;
    localActionMsg[fleet] =
      action === "start" ? "starting server…" : action === "team_up" ? "starting team…" : action === "stop" ? "stopping…" : "stopping team…";
    try {
      await withTimeout(localHerdAction(fleet, action), action === "team_up" ? 185000 : 30000, `${action} ${fleet}`);
      localActionMsg[fleet] = "";
      void poll();
    } catch (e) {
      localActionMsg[fleet] = String(e);
    } finally {
      localActionBusy[fleet] = false;
    }
  }

  // Local herd brain switcher (across local and remote brains).
  interface BrainOption {
    key: string;
    name: string;
    url: string;
    local: boolean;
  }
  let knownBrains = $state<BrainSummary[]>([]);
  let switchFleet = $state<string | null>(null);
  let switchPreset = $state("custom");
  let switchCustomName = $state("");
  let switchCustomUrl = $state("");
  let switchRequired = $state(false);
  let switchSaving = $state(false);
  let switchErr = $state<string | null>(null);
  let brainSwitchMsg = $state<Record<string, string>>({});

  const brainOptions = $derived.by((): BrainOption[] => {
    const byKey: Record<string, BrainOption> = {};
    for (const b of knownBrains) {
      if (b.transport !== "http" || !/^https?:\/\//i.test(b.endpoint)) continue;
      const key = normalizeEndpoint(b.endpoint);
      const safeName = b.name.replace(/[^A-Za-z0-9_.-]+/g, "-").replace(/^-+/, "") || "brain";
      byKey[key] = { key, name: safeName, url: b.endpoint.trim(), local: isLocalEndpoint(b.endpoint) };
    }
    for (const fl of st?.fleets ?? []) {
      if (!fl.brain?.url || !/^https?:\/\//i.test(fl.brain.url)) continue;
      const key = normalizeEndpoint(fl.brain.url);
      if (!byKey[key]) {
        const safeName = fl.brain.name.replace(/[^A-Za-z0-9_.-]+/g, "-").replace(/^-+/, "") || "brain";
        byKey[key] = { key, name: safeName, url: fl.brain.url.trim(), local: isLocalEndpoint(fl.brain.url) };
      }
    }
    return Object.values(byKey).sort((a, b) => Number(b.local) - Number(a.local) || a.name.localeCompare(b.name));
  });

  async function openBrainSwitch(f: FleetSnapshot): Promise<void> {
    if (switchFleet === f.name) {
      switchFleet = null;
      switchErr = null;
      return;
    }
    switchFleet = f.name;
    switchErr = null;
    switchRequired = f.brain?.required ?? false;
    knownBrains = await listBrains().catch(() => [] as BrainSummary[]);
    if (f.brain?.url) {
      const curKey = normalizeEndpoint(f.brain.url);
      const hit = brainOptions.find((o) => o.key === curKey);
      if (hit) {
        switchPreset = hit.key;
        switchCustomName = hit.name;
        switchCustomUrl = hit.url;
      } else {
        switchPreset = "custom";
        switchCustomName = f.brain.name;
        switchCustomUrl = f.brain.url;
      }
    } else if (brainOptions.length > 0) {
      switchPreset = brainOptions[0].key;
      switchCustomName = brainOptions[0].name;
      switchCustomUrl = brainOptions[0].url;
    } else {
      switchPreset = "custom";
      switchCustomName = "local-brain";
      switchCustomUrl = "";
    }
  }

  async function saveBrainSwitch(f: FleetSnapshot): Promise<void> {
    const picked = switchPreset === "custom" ? null : brainOptions.find((o) => o.key === switchPreset);
    const brainName = (picked ? picked.name : switchCustomName).trim();
    const brainUrl = (picked ? picked.url : switchCustomUrl).trim();
    if (!brainName || !brainUrl) {
      switchErr = "Brain name and URL are required.";
      return;
    }
    switchSaving = true;
    switchErr = null;
    try {
      const res = await localHerdBrainSet({
        fleet: f.name,
        brainName,
        brainUrl,
        required: switchRequired,
      });
      switchFleet = null;
      brainSwitchMsg[f.name] = f.agents.length
        ? `switched to ${res.brainName} (restart agents to reload MCP)`
        : `switched to ${res.brainName}`;
      void refreshNow();
    } catch (e) {
      switchErr = String(e);
    } finally {
      switchSaving = false;
    }
  }

  // Local herd inbox switcher (shared, dedicated per-herd, or named inbox).
  interface InboxOption {
    id: string;
    scope: string;
    mode: "shared" | "herd" | "named";
    label: string;
  }
  let knownInboxes = $state<InboxDescriptor[]>([]);
  let switchInboxFleet = $state<string | null>(null);
  let switchInboxPreset = $state("shared");
  let switchInboxCustomId = $state("");
  let switchInboxSaving = $state(false);
  let switchInboxErr = $state<string | null>(null);
  let inboxSwitchMsg = $state<Record<string, string>>({});

  function inboxOptionsFor(f: FleetSnapshot): InboxOption[] {
    const byId: Record<string, InboxOption> = {
      shared: { id: "shared", scope: "shared", mode: "shared", label: "shared (default)" },
    };
    for (const ib of knownInboxes) {
      if (!ib.id || byId[ib.id]) continue;
      const mode: "shared" | "herd" | "named" =
        ib.scope === "shared" ? "shared" : ib.scope === "herd" ? "herd" : "named";
      byId[ib.id] = { id: ib.id, scope: ib.scope, mode, label: `${ib.id} (${ib.scope})` };
    }
    for (const fl of st?.fleets ?? []) {
      const ib = fl.inbox;
      if (!ib?.id || byId[ib.id]) continue;
      const mode: "shared" | "herd" | "named" =
        ib.scope === "shared" ? "shared" : ib.scope === "herd" ? "herd" : "named";
      byId[ib.id] = { id: ib.id, scope: ib.scope, mode, label: `${ib.id} (${ib.scope})` };
    }
    const dedicatedKey = f.name;
    if (!byId[dedicatedKey]) {
      byId[dedicatedKey] = {
        id: dedicatedKey,
        scope: "herd",
        mode: "herd",
        label: `Dedicated for ${f.name} (${f.name})`,
      };
    }
    return Object.values(byId).sort((a, b) => {
      if (a.id === "shared") return -1;
      if (b.id === "shared") return 1;
      return a.id.localeCompare(b.id);
    });
  }

  async function openInboxSwitch(f: FleetSnapshot): Promise<void> {
    if (switchInboxFleet === f.name) {
      switchInboxFleet = null;
      switchInboxErr = null;
      return;
    }
    switchInboxFleet = f.name;
    switchInboxErr = null;
    const snap = await localHerdInboxRead().catch(() => null);
    knownInboxes = snap?.inboxes ?? [];
    const curId = f.inbox?.id ?? "shared";
    const opts = inboxOptionsFor(f);
    if (opts.some((o) => o.id === curId)) {
      switchInboxPreset = curId;
      switchInboxCustomId = "";
    } else {
      switchInboxPreset = "__custom__";
      switchInboxCustomId = curId;
    }
  }

  async function saveInboxSwitch(f: FleetSnapshot): Promise<void> {
    let inboxId: string;
    let mode: "shared" | "herd" | "named" | null;
    if (switchInboxPreset === "__custom__") {
      inboxId = switchInboxCustomId.trim().toLowerCase();
      mode = inboxId === "shared" ? "shared" : "named";
    } else {
      const picked = inboxOptionsFor(f).find((o) => o.id === switchInboxPreset);
      inboxId = picked ? picked.id : switchInboxPreset;
      mode = picked ? picked.mode : null;
    }
    if (!/^[a-z0-9][a-z0-9-]{0,47}$/.test(inboxId)) {
      switchInboxErr = "Inbox ID must use lowercase letters, digits, and dashes.";
      return;
    }
    switchInboxSaving = true;
    switchInboxErr = null;
    try {
      const res = await localHerdInboxSet({ fleet: f.name, inboxId, mode });
      switchInboxFleet = null;
      inboxSwitchMsg[f.name] = res.note
        ? `inbox → ${res.inboxId} (custom bin/herd-inbox detected)`
        : `inbox → ${res.inboxId}`;
      void refreshNow();
    } catch (e) {
      switchInboxErr = String(e);
    } finally {
      switchInboxSaving = false;
    }
  }

  let warpMsg = $state<string | null>(null);
  let warpOpening = $state(false);

  // The in-app eye spins only while something the user is waiting on is loading.
  $effect(() => {
    uiBusy.set("fleet", busy);
  });
  onDestroy(() => uiBusy.set("fleet", false));

  const busy = $derived(
    ipcError === null &&
      (!st ||
        (st.updatedAtMs === 0 && !st.lastError) ||
        manualRefreshSince !== null ||
        Object.values(herdOpening).some(Boolean) ||
        Object.values(localActionBusy).some(Boolean) ||
        switchSaving ||
        switchInboxSaving ||
        drillLoading ||
        warpOpening),
  );
  async function openInWarp(): Promise<void> {
    if (!drill) return;
    warpMsg = "opening Warp…";
    warpOpening = true;
    try {
      await withTimeout(herdOpenInWarp(drill.fleet, drill.agent), 8000, "Open in Warp");
      warpMsg = "opened in Warp — detach with ctrl+b q";
    } catch (e) {
      warpMsg = String(e);
    } finally {
      warpOpening = false;
    }
  }

  const visibleFleets = $derived(st?.fleets ?? []);

  function closeDrill(): void {
    drill = null;
    drillText = "";
    warpMsg = null;
    drawerExpanded = false;
  }
</script>

<div class="fleet-cc" class:has-drawer={Boolean(drill)} class:drawer-expanded={Boolean(drill && drawerExpanded)} data-testid="fleet-board">
  <div class="fcc-main">
  <header class="fcc-chrome">
    <h2 class="fcc-title">Fleets</h2>
    <span class="fcc-sub">
      {visibleFleets.length} local herd{visibleFleets.length === 1 ? "" : "s"}
    </span>
    <span class="fcc-spacer"></span>
    {#if st?.refreshing}<span class="fcc-ts">reading…</span>{/if}
    {#if st && st.updatedAtMs > 0}<span class="fcc-ts">updated {ago(st.updatedAtMs)}</span>{/if}
    <EventCoverage />
    <button
      class="fcc-btn"
      onclick={() => (showCreate = !showCreate)}
      aria-expanded={showCreate}
      title="Create a new local herd from your fleet-config repo"
      data-testid="open-local-herd-create"
    >+ New local herd</button>
    <button class="fcc-btn" onclick={() => (showAlerts = !showAlerts)} aria-expanded={showAlerts} title="Notifications (ntfy)" data-testid="open-alert-settings">Notifications</button>
    <button class="fcc-btn" onclick={refreshNow} title="Read every local herd now">↻ Refresh</button>
  </header>

  {#if showCreate}
    <LocalHerdCreate onClose={() => (showCreate = false)} onCreated={() => void refreshNow()} />
  {/if}

  {#if showAlerts}
    <Notifications onClose={() => (showAlerts = false)} />
  {/if}

  {#if ipcError}
    <div class="fcc-banner err">App bridge error: {ipcError}</div>
  {:else if st?.lastError}
    <div class="fcc-banner err">{st.lastError}</div>
  {/if}

  <div class="fcc-rows">
    {#if !st || (st.updatedAtMs === 0 && !st.lastError)}
      <p class="fcc-empty">Scanning local herds under ~/herd-*…</p>
    {:else if visibleFleets.length === 0}
      <p class="fcc-empty" data-testid="local-empty">No local herds found under ~/herd-*. Click “+ New local herd” to create one from your fleet-config repo.</p>
    {/if}

    {#each visibleFleets as f (f.name)}
      <section class="fcc-row" class:offline={!f.serviceActive} aria-label={`Fleet ${f.name}`}>
        <div class="fcc-fleet">
          <div class="fcc-fleet-head">
            <span class="dot" class:on={f.serviceActive} class:off={!f.serviceActive}></span>
            <span class="fcc-fleet-name">{f.name}</span>
            {#if f.local}<span class="badge local" title="Local herd on this machine" data-testid="local-fleet-{f.name}">local</span>{/if}
          </div>
          {#if f.session}<div class="fcc-meta">session {f.session}</div>{/if}
          {#if f.local}
            {@const ibId = f.inbox?.id ?? "shared"}
            {@const ibScope = f.inbox?.scope ?? "shared"}
            <div class="fcc-inbox-line" data-testid="fleet-inbox-{f.name}">
              <span class="fcc-meta">inbox</span>
              {#if onOpenInbox}
                <button
                  type="button"
                  class="badge inbox-id"
                  class:local={ibScope !== "shared"}
                  onclick={() => onOpenInbox?.(f.name, ibId)}
                  title={f.inbox?.root ?? "Default shared inbox"}
                  data-testid="fleet-inbox-id-{f.name}"
                >{ibId}</button>
              {:else}
                <span
                  class="badge inbox-id"
                  class:local={ibScope !== "shared"}
                  title={f.inbox?.root ?? "Default shared inbox"}
                  data-testid="fleet-inbox-id-{f.name}"
                >{ibId}</span>
              {/if}
              <button
                type="button"
                class="fcc-mini-btn"
                onclick={() => void openInboxSwitch(f)}
                aria-expanded={switchInboxFleet === f.name}
                title="Switch inbox for this local herd"
                data-testid="switch-inbox-{f.name}"
              >{switchInboxFleet === f.name ? "Cancel" : "Switch"}</button>
            </div>
            {#if inboxSwitchMsg[f.name]}
              <div class="fcc-meta fcc-herd-msg" data-testid="switch-inbox-msg-{f.name}">{inboxSwitchMsg[f.name]}</div>
            {/if}
            {#if switchInboxFleet === f.name}
              <div class="fcc-brain-editor" data-testid="switch-inbox-editor-{f.name}">
                <select
                  class="fcc-select"
                  bind:value={switchInboxPreset}
                  aria-label="Select inbox"
                  data-testid="switch-inbox-select-{f.name}"
                >
                  {#each inboxOptionsFor(f) as opt (opt.id)}
                    <option value={opt.id}>{opt.label}</option>
                  {/each}
                  <option value="__custom__">New named inbox…</option>
                </select>
                {#if switchInboxPreset === "__custom__"}
                  <input
                    type="text"
                    class="fcc-input"
                    bind:value={switchInboxCustomId}
                    placeholder="e.g. client-alpha"
                    autocomplete="off"
                    spellcheck="false"
                    data-testid="switch-inbox-id-{f.name}"
                  />
                {/if}
                {#if switchInboxErr}
                  <div class="fcc-meta err fcc-herd-msg" data-testid="switch-inbox-err-{f.name}">{switchInboxErr}</div>
                {/if}
                <div class="fcc-brain-editor-actions">
                  <button
                    type="button"
                    class="fcc-btn"
                    disabled={switchInboxSaving}
                    onclick={() => void saveInboxSwitch(f)}
                    data-testid="switch-inbox-save-{f.name}"
                  >{switchInboxSaving ? "Saving…" : "Save"}</button>
                </div>
              </div>
            {/if}
          {/if}
          <div class="fcc-state">
            {#if f.serviceActive}running{:else}<span class="err">server down</span>{/if}
          </div>
          {#if (f.serviceActive && f.agents.length) || (f.local && (f.localManaged || onOpenInbox))}
            <div class="fcc-fleet-actions">
              {#if f.serviceActive && f.agents.length}
                <button
                  type="button"
                  class="fcc-btn"
                  onclick={() => void openHerdInWarp(f.name)}
                  disabled={herdOpening[f.name]}
                  title={`Open all ${f.agents.length} agents as one Warp tab (“${f.name.toUpperCase()} HERD”), one pane per agent`}
                  data-testid="open-herd-{f.name}"
                >Open herd in Warp</button>
              {/if}
              {#if f.local && onOpenInbox}
                <button
                  type="button"
                  class="fcc-btn"
                  onclick={() => onOpenInbox?.(f.name, f.inbox?.id ?? null)}
                  title="Open read-only Herd Inbox for this local herd"
                  data-testid="open-inbox-{f.name}"
                >Inbox</button>
              {/if}
              {#if f.local && f.localManaged}
                {#if !f.serviceActive}
                  <button
                    type="button"
                    class="fcc-btn"
                    onclick={() => void runLocalAction(f.name, "start")}
                    disabled={localActionBusy[f.name]}
                    title="Start this herd's Herdr server"
                    data-testid="local-start-{f.name}"
                  >Start</button>
                {:else}
                  {#if f.agents.length === 0}
                    <button
                      type="button"
                      class="fcc-btn"
                      onclick={() => void runLocalAction(f.name, "team_up")}
                      disabled={localActionBusy[f.name]}
                      title="Launch all agent tabs for this herd (herd-team up)"
                      data-testid="local-team-up-{f.name}"
                    >Start team</button>
                  {/if}
                  <button
                    type="button"
                    class="fcc-btn"
                    onclick={() => void runLocalAction(f.name, "stop")}
                    disabled={localActionBusy[f.name]}
                    title="Stop this herd's Herdr server"
                    data-testid="local-stop-{f.name}"
                  >Stop</button>
                {/if}
              {/if}
            </div>
            {#if herdMsg[f.name]}<div class="fcc-meta fcc-herd-msg" data-testid="herd-msg-{f.name}">{herdMsg[f.name]}</div>{/if}
            {#if localActionMsg[f.name]}<div class="fcc-meta fcc-herd-msg" data-testid="local-action-msg-{f.name}">{localActionMsg[f.name]}</div>{/if}
          {/if}
        </div>

        <div class="fcc-brain">
          <div class="fcc-colhdr fcc-brain-hdr">
            <span>Brain</span>
            {#if f.local}
              <button
                type="button"
                class="fcc-mini-btn"
                onclick={() => void openBrainSwitch(f)}
                aria-expanded={switchFleet === f.name}
                title="Switch brain (local or remote) for this local herd"
                data-testid="switch-brain-{f.name}"
              >{switchFleet === f.name ? "Cancel" : "Switch"}</button>
            {/if}
          </div>
          {#if f.brain}
            <div class="fcc-brain-row">
              <span class="dot" class:on={f.brain.reachable} class:off={!f.brain.reachable}></span>
              {#if onOpenBrain}
                {@const url = f.brain.url}
                <button type="button" class="fcc-brain-name fcc-link-btn" onclick={() => onOpenBrain?.(url)} title="Open in the Brains control center">{f.brain.name}</button>
              {:else}
                <span class="fcc-brain-name">{f.brain.name}</span>
              {/if}
              {#if isLocalEndpoint(f.brain.url)}<span class="badge local" title="Locally running brain on this machine" data-testid="local-brain-{f.name}">local</span>{/if}
              {#if f.brain.required}<span class="badge gate" title="fleet server refuses to start until this brain answers">gate</span>{/if}
              {#if f.brain.mcpConnected === true}<span class="badge ok" title="claude mcp list: connected">mcp ✓</span>
              {:else if f.brain.mcpConnected === false}<span class="badge bad" title="claude mcp list: not connected">mcp ✗</span>{/if}
            </div>
            <div class="fcc-meta brain-url" title={f.brain.url}>{f.brain.url}</div>
            <div class="fcc-meta" class:err={!f.brain.reachable}>{f.brain.reachable ? "reachable" : "unreachable"}</div>
          {:else}
            <div class="fcc-meta dim">no brain configured</div>
          {/if}
          {#if brainSwitchMsg[f.name]}
            <div class="fcc-meta fcc-herd-msg" data-testid="switch-brain-msg-{f.name}">{brainSwitchMsg[f.name]}</div>
          {/if}
          {#if f.local && switchFleet === f.name}
            <div class="fcc-brain-editor" data-testid="switch-brain-editor-{f.name}">
              <select class="fcc-select" bind:value={switchPreset} aria-label="Select brain" data-testid="switch-brain-select-{f.name}">
                {#each brainOptions as opt (opt.key)}
                  <option value={opt.key}>{opt.name} ({opt.local ? "local" : "remote"})</option>
                {/each}
                <option value="custom">Custom brain…</option>
              </select>
              {#if switchPreset === "custom"}
                <input
                  type="text"
                  class="fcc-input"
                  bind:value={switchCustomName}
                  placeholder="brain MCP name"
                  autocomplete="off"
                  spellcheck="false"
                  data-testid="switch-brain-name-{f.name}"
                />
                <input
                  type="text"
                  class="fcc-input"
                  bind:value={switchCustomUrl}
                  placeholder="https://... or http://127.0.0.1:8080/mcp"
                  autocomplete="off"
                  spellcheck="false"
                  data-testid="switch-brain-url-{f.name}"
                />
              {/if}
              <label class="fcc-check">
                <input type="checkbox" bind:checked={switchRequired} data-testid="switch-brain-required-{f.name}" />
                <span>gate (BRAIN_REQUIRED=1)</span>
              </label>
              {#if switchErr}<div class="fcc-meta err fcc-herd-msg" data-testid="switch-brain-err-{f.name}">{switchErr}</div>{/if}
              <div class="fcc-brain-editor-actions">
                <button
                  type="button"
                  class="fcc-btn"
                  disabled={switchSaving}
                  onclick={() => void saveBrainSwitch(f)}
                  data-testid="switch-brain-save-{f.name}"
                >{switchSaving ? "Saving…" : "Save"}</button>
              </div>
            </div>
          {/if}
        </div>

        <div class="fcc-herd">
          <div class="fcc-colhdr">Herd <span class="fcc-herd-sum">{agentSummary(f)}</span></div>
          {#if f.serviceActive && f.agents.length}
            <div class="fcc-agents">
              {#each f.agents as a (a.name)}
                <button
                  type="button"
                  class="fcc-agent"
                  class:selected={drill?.fleet === f.name && drill?.agent === a.name}
                  onclick={() => openDrill(f.name, a.name, a.title, Boolean(f.local))}
                  title={`${a.name} · ${a.status}${a.cwd ? " · " + a.cwd : ""} — click for live view`}
                >
                  <span class="dot {statusClass(a.status)}"></span>
                  <span class="fcc-agent-name">{a.title}</span>
                  <span class="fcc-agent-status {statusClass(a.status)}">{a.status}</span>
                  {#if project(a.cwd)}<span class="fcc-agent-proj">{project(a.cwd)}</span>{/if}
                </button>
              {/each}
            </div>
          {:else if !f.serviceActive}
            <div class="fcc-meta dim">{f.error ?? "herdr server not running"}</div>
          {:else}
            <div class="fcc-meta dim">no agents running</div>
          {/if}
        </div>
      </section>
    {/each}
  </div>
  </div>

{#if drill}
  <aside
    class="fcc-drawer"
    aria-label={`Agent ${drill.agent}`}
    data-testid="agent-drawer"
    style:width={drawerExpanded ? undefined : `${drawerW}px`}
  >
    {#if !drawerExpanded}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
      <div
        class="fcc-drawer-resize"
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize terminal panel"
        aria-valuenow={drawerW}
        aria-valuemin={DRAWER_MIN}
        aria-valuemax={drawerMax()}
        tabindex="0"
        data-testid="drawer-resize"
        onpointerdown={startDrawerResize}
        onkeydown={drawerResizeKey}
      ></div>
    {/if}
    <header class="fcc-drawer-head">
      <div>
        <div class="fcc-drawer-title">{drill.title}</div>
        <div class="fcc-meta">{#if drill.local}local · {/if}{drill.fleet} · {drill.agent}</div>
      </div>
      <div class="fcc-drawer-actions">
        <button
          type="button"
          class="fcc-btn"
          onclick={() => (drawerExpanded = !drawerExpanded)}
          title={drawerExpanded ? "Return to split view" : "Expand terminal to full width"}
          data-testid="drawer-expand"
        >{drawerExpanded ? "Split" : "Expand"}</button>
        <button class="fcc-btn" onclick={() => void openInWarp()} title="Attach to this agent in a new Warp tab" data-testid="open-in-warp">Open in Warp</button>
        <button class="fcc-btn" onclick={closeDrill} aria-label="Close">✕</button>
      </div>
    </header>
    {#if warpMsg}<div class="fcc-meta fcc-warp-msg">{warpMsg}</div>{/if}
    <div class="fcc-drawer-tabs">
      <button class="fcc-tab" class:active={drillMode === "read"} onclick={() => { drillMode = "read"; void loadDrill(); }}>Snapshot</button>
      <button class="fcc-tab" class:active={drillMode === "explain"} onclick={() => { drillMode = "explain"; void loadDrill(); }}>Explain</button>
      <button class="fcc-tab" class:active={drillMode === "terminal"} onclick={() => { drillMode = "terminal"; }} data-testid="drill-tab-terminal">Terminal</button>
      <span class="fcc-spacer"></span>
      {#if drillMode !== "terminal"}
        <button class="fcc-btn" onclick={() => void loadDrill()} title="Re-read" data-testid="drill-refresh">↻</button>
      {/if}
    </div>
    {#if drillMode === "terminal"}
      {#key `${drill.fleet}:${drill.agent}`}
        <AgentTerminal fleet={drill.fleet} agent={drill.agent} />
      {/key}
    {:else}
      <pre class="fcc-drawer-body" data-testid="drill-body">{drillLoading ? "loading…" : drillText || "(empty)"}</pre>
    {/if}
  </aside>
{/if}
</div>

<style>
  .fleet-cc {
    display: flex;
    flex-direction: row;
    min-height: 0;
    min-width: 0;
    flex: 1;
    overflow: hidden;
    background: var(--bg);
    color: var(--fg);
  }
  .fcc-main {
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    container-type: inline-size;
  }
  .fleet-cc.drawer-expanded .fcc-main {
    display: none;
  }
  .fcc-chrome {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 10px;
    padding: 10px 14px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-side);
  }
  .fcc-fleet-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 6px;
  }
  .fcc-herd-msg {
    white-space: normal;
  }
  .fcc-link-btn {
    font: inherit;
    color: inherit;
    background: none;
    border: 0;
    padding: 0;
    cursor: pointer;
    text-decoration: underline;
    text-decoration-color: var(--border);
    text-underline-offset: 2px;
  }
  .fcc-link-btn:hover {
    text-decoration-color: currentColor;
  }
  .fcc-title {
    margin: 0;
    font-size: 1.05em;
    font-weight: 650;
  }
  .fcc-sub {
    font-size: 0.8em;
    color: var(--fg-dim);
    font-family: var(--font-mono);
  }
  .fcc-spacer {
    flex: 1;
  }
  .fcc-ts {
    font-size: 0.75em;
    color: var(--fg-dim);
  }
  .fcc-btn {
    font: inherit;
    font-size: 0.8em;
    padding: 2px 10px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    color: var(--fg);
    cursor: pointer;
  }
  .fcc-btn:hover:not(:disabled) {
    border-color: var(--accent);
  }
  .fcc-btn:disabled {
    opacity: 0.55;
    cursor: default;
  }
  .fcc-rows {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px;
    overflow: auto;
    min-height: 0;
  }
  .fcc-row {
    display: grid;
    grid-template-columns: minmax(170px, 210px) minmax(190px, 250px) minmax(0, 1fr);
    column-gap: 18px;
    align-items: stretch;
    border: 1px solid var(--border);
    border-radius: 8px;
    padding: 12px 14px;
    background: var(--bg-side);
  }
  .fcc-row.offline {
    opacity: 0.6;
  }
  .fcc-fleet,
  .fcc-brain,
  .fcc-herd {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .fcc-fleet-head {
    display: flex;
    align-items: center;
    gap: 7px;
  }
  .fcc-fleet-name {
    font-weight: 650;
    font-size: 1em;
    text-transform: capitalize;
  }
  .fcc-colhdr {
    font-size: 0.72em;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--fg-dim);
    margin-bottom: 2px;
  }
  .fcc-herd-sum {
    text-transform: none;
    letter-spacing: 0;
    margin-left: 6px;
    color: var(--fg-dim);
  }
  .fcc-meta {
    font-size: 0.78em;
    color: var(--fg-dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .fcc-meta.dim {
    opacity: 0.7;
  }
  .brain-url {
    font-family: var(--font-mono);
    font-size: 0.72em;
  }
  .fcc-state {
    font-size: 0.8em;
    margin-top: 2px;
  }
  .err {
    color: var(--danger);
  }
  .fcc-brain-row {
    display: flex;
    align-items: center;
    gap: 7px;
    flex-wrap: wrap;
  }
  .fcc-brain-hdr {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }
  .fcc-mini-btn {
    font: inherit;
    font-size: 0.92em;
    letter-spacing: 0;
    text-transform: none;
    padding: 0 6px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg);
    color: var(--fg-dim);
    cursor: pointer;
  }
  .fcc-mini-btn:hover {
    color: var(--fg);
    border-color: var(--accent);
  }
  .fcc-brain-editor {
    display: flex;
    flex-direction: column;
    gap: 5px;
    margin-top: 6px;
    padding: 6px 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
  }
  .fcc-select,
  .fcc-input {
    font: inherit;
    font-size: 0.78em;
    padding: 3px 6px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg-side);
    color: var(--fg);
    min-width: 0;
  }
  .fcc-check {
    display: flex;
    align-items: center;
    gap: 5px;
    font-size: 0.74em;
    color: var(--fg-dim);
    cursor: pointer;
  }
  .fcc-brain-editor-actions {
    display: flex;
    gap: 6px;
  }
  .fcc-brain-name {
    font-weight: 550;
  }
  .badge {
    font-size: 0.66em;
    padding: 0 5px;
    border-radius: 999px;
    border: 1px solid currentColor;
  }
  .badge.gate {
    color: var(--warn);
  }
  .badge.local {
    color: var(--accent);
  }
  .fcc-inbox-line {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
    margin-top: 1px;
  }
  .badge.inbox-id {
    font-family: var(--font-mono);
    background: none;
    color: var(--fg-dim);
    cursor: pointer;
    line-height: 1.4;
  }
  .badge.inbox-id.local {
    color: var(--accent);
  }
  .badge.inbox-id:hover {
    color: var(--fg);
    border-color: var(--accent);
  }
  .badge.ok {
    color: #3aa76d;
  }
  .badge.bad {
    color: #d9534f;
  }
  .fcc-banner {
    padding: 6px 14px;
    font-size: 0.8em;
    border-bottom: 1px solid var(--border);
  }
  .fcc-banner.err {
    color: #d9534f;
    background: rgba(217, 83, 79, 0.08);
  }
  .fcc-agents {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(190px, 1fr));
    gap: 6px;
  }
  .fcc-agent {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    min-width: 0;
    cursor: pointer;
    font: inherit;
    text-align: left;
    color: var(--fg);
  }
  .fcc-agent:hover,
  .fcc-agent.selected {
    border-color: var(--accent);
  }
  .fcc-agent.selected {
    background: var(--bg-side);
  }
  .fcc-agent-name {
    font-size: 0.82em;
    font-weight: 550;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .fcc-agent-status {
    font-size: 0.68em;
    margin-left: auto;
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }
  .fcc-agent-proj {
    font-size: 0.68em;
    color: var(--fg-dim);
    font-family: var(--font-mono);
    max-width: 90px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    flex: 0 0 auto;
    background: var(--fg-dim);
    display: inline-block;
  }
  .dot.on,
  .dot.idle {
    background: #3aa76d;
  }
  .dot.working {
    background: #e0a53a;
    box-shadow: 0 0 0 3px rgba(224, 165, 58, 0.18);
  }
  .dot.blocked {
    background: #d9534f;
  }
  .dot.done {
    background: #4a8fd0;
  }
  .dot.off,
  .dot.unknown {
    background: #8a8a8a;
  }
  .fcc-agent-status.working {
    color: #c8881f;
  }
  .fcc-agent-status.blocked {
    color: #d9534f;
  }
  .fcc-agent-status.idle {
    color: #3aa76d;
  }
  .fcc-agent-status.done {
    color: #4a8fd0;
  }
  .fcc-empty {
    color: var(--fg-dim);
    padding: 20px;
    text-align: center;
  }
  .fcc-empty.err {
    color: var(--danger);
  }
  /* Drill-down split pane */
  .fcc-drawer {
    position: relative;
    flex: 0 0 auto;
    min-width: 360px;
    max-width: 80%;
    height: 100%;
    min-height: 0;
    background: var(--bg);
    border-left: 1px solid var(--border);
    display: flex;
    flex-direction: column;
  }
  .fleet-cc.drawer-expanded .fcc-drawer {
    flex: 1 1 100%;
    width: 100%;
    max-width: 100%;
    min-width: 0;
    border-left: 0;
  }
  .fcc-drawer-resize {
    position: absolute;
    left: -3px;
    top: 0;
    bottom: 0;
    width: 7px;
    cursor: col-resize;
    z-index: 2;
  }
  .fcc-drawer-resize:hover,
  .fcc-drawer-resize:focus-visible {
    background: var(--accent);
    opacity: 0.5;
    outline: none;
  }
  .fcc-drawer-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
    padding: 12px 14px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-side);
  }
  .fcc-drawer-title {
    font-weight: 650;
  }
  .fcc-drawer-actions {
    display: flex;
    gap: 6px;
  }
  .fcc-warp-msg {
    padding: 4px 14px;
    white-space: normal;
  }
  .fcc-drawer-tabs {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 14px;
    border-bottom: 1px solid var(--border);
  }
  .fcc-tab {
    font: inherit;
    font-size: 0.82em;
    padding: 3px 12px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    color: var(--fg);
    cursor: pointer;
  }
  .fcc-tab.active {
    background: var(--bg-side);
    border-color: var(--accent);
    font-weight: 600;
  }
  .fcc-drawer-body {
    flex: 1;
    margin: 0;
    padding: 12px 14px;
    overflow: auto;
    font-family: var(--font-mono);
    font-size: 0.78em;
    line-height: 1.4;
    white-space: pre-wrap;
    word-break: break-word;
    color: var(--fg);
  }
  @container (max-width: 820px) {
    .fcc-row {
      grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
      row-gap: 10px;
    }
    .fcc-herd {
      grid-column: 1 / -1;
    }
  }
  @container (max-width: 480px) {
    .fcc-row {
      grid-template-columns: 1fr;
    }
    .fcc-agents {
      grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
    }
  }
</style>
