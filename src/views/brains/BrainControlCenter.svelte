<script lang="ts">
  // One brain's control center (LCC-29 OAuth + LCC-30 Control Center dashboard + live MCP tools).
  // When a Control Center URL is configured for this brain, the Control Center dashboard opens
  // immediately as a first-class surface alongside the direct MCP inspector. Every value comes from
  // a live or cached read — nothing is invented, and all brain output is rendered as text.
  import { onDestroy, onMount } from "svelte";
  import { brainPublicInfo, brainRead, connectBrain, getBrainCapabilities } from "../../ipc/brain";
  import { parseBrainError, type BrainPublicInfo, type BrainSummary, type ToolInfo } from "../../ipc/brain-types";
  import { dashboardSettings } from "../../ipc/dashboard";
  import { uiBusy } from "../shell/ui-busy.svelte";
  import DashboardPanel from "./dashboard/DashboardPanel.svelte";
  import {
    addBlocker,
    parseBrainHealth,
    parseIdentity,
    parseIngestLog,
    parsePages,
    parseSchemaStats,
    relTime,
    type BrainEntry,
    type BrainHealthBands,
    type Identity,
    type LogRow,
    type PageRow,
    type SchemaStats,
  } from "./brains-model";

  let {
    entry,
    onAdd,
    onEdit,
    onChanged,
  }: {
    entry: BrainEntry;
    onAdd: () => void;
    onEdit: (b: BrainSummary) => void;
    onChanged: () => void;
  } = $props();

  type Surface = "dashboard" | "mcp";
  type Tab = "overview" | "pages" | "ingest" | "health" | "tools";

  // svelte-ignore state_referenced_locally
  const busyKey = `brain:${entry.key}`;
  let pending = $state(0);
  $effect(() => uiBusy.set(busyKey, pending > 0));
  onDestroy(() => uiBusy.set(busyKey, false));

  async function track<T>(p: Promise<T>): Promise<T> {
    pending++;
    try {
      return await p;
    } finally {
      pending--;
    }
  }

  let publicInfo = $state<BrainPublicInfo | null>(null);
  let tools = $state<ToolInfo[] | null>(null);
  let identity = $state<Identity | null>(null);
  let stats = $state<SchemaStats | null>(null);
  let health = $state<BrainHealthBands | null>(null);
  let pages = $state<PageRow[] | null>(null);
  let ingest = $state<LogRow[] | null>(null);
  let liveError = $state<string | null>(null);
  let errors = $state<Partial<Record<Tab | "identity" | "stats", string>>>({});
  let surface = $state<Surface>("mcp");
  let ccConfigured = $state<boolean | null>(null);
  let tab = $state<Tab>("overview");
  let showConfig = $state(false);
  let pagesFilter = $state("");
  let toolsFilter = $state("");
  let loadedAt = $state<number | null>(null);
  let liveGen = 0;

  const b = $derived(entry.configured);
  const canRead = $derived(!!b && b.enabled && b.scopes.includes("read") && (b.auth === "none" || b.hasCredential));
  const has = (name: string): boolean => !!tools?.some((t) => t.name === name);
  const blocker = $derived(entry.configured ? null : addBlocker(entry.endpoint));

  function errText(e: unknown): string {
    const p = parseBrainError(e);
    if (p.code === "auth_required") return "The brain rejected the credential (or none is set). Use Edit to set a read token.";
    return p.message || String(e);
  }

  async function read(tool: string, args: Record<string, unknown> = {}): Promise<string> {
    if (!b) throw new Error("not configured");
    const r = await track(brainRead(b.id, tool, args));
    if (r.isError) throw new Error(r.text.slice(0, 300) || `${tool} returned an error`);
    return r.text;
  }

  async function loadPublic(): Promise<void> {
    if (!b) return;
    try {
      publicInfo = await track(brainPublicInfo(b.id));
    } catch (e) {
      publicInfo = { endpoint: b.endpoint, health: null, authServers: [], scopesSupported: [], error: errText(e) };
    }
  }

  async function checkDashboardStatus(): Promise<void> {
    if (!b) return;
    try {
      const st = await dashboardSettings.status(b.id);
      ccConfigured = st.configured;
      if (st.configured) surface = "dashboard";
    } catch {
      ccConfigured = false;
    }
  }

  async function loadLive(): Promise<void> {
    if (!b || !canRead) return;
    const gen = ++liveGen;
    liveError = null;
    errors = {};

    // Ensure a single live MCP connection BEFORE fanning out concurrent `brain_read` calls.
    // Otherwise multiple `surface_ctx` calls race into `connect()` and close each other's session.
    if (b.health !== "connected") {
      try {
        const h = await track(connectBrain(b.id));
        if (gen !== liveGen) return;
        if (h.state === "authRequired") {
          liveError = "The brain rejected the credential (or none is set). Use Edit or Sign in.";
          return;
        }
        if (h.state !== "connected") {
          liveError = h.detail ? `Could not connect: ${h.detail}` : `Connection state: ${h.state}`;
          return;
        }
      } catch (e) {
        if (gen === liveGen) liveError = errText(e);
        return;
      }
    }

    let discovered: ToolInfo[];
    try {
      discovered = (await track(getBrainCapabilities(b.id))).tools;
      if (gen !== liveGen) return;
      tools = discovered;
    } catch (e) {
      if (gen === liveGen) liveError = errText(e);
      return;
    }

    const offered = (name: string): boolean => discovered.some((t) => t.name === name);
    const jobs: Promise<void>[] = [];
    if (offered("get_brain_identity"))
      jobs.push(
        read("get_brain_identity")
          .then((t) => {
            if (gen === liveGen) identity = parseIdentity(t);
          })
          .catch((e: unknown) => {
            if (gen === liveGen) errors = { ...errors, identity: errText(e) };
          }),
      );
    if (offered("schema_stats"))
      jobs.push(
        read("schema_stats")
          .then((t) => {
            if (gen === liveGen) stats = parseSchemaStats(t);
          })
          .catch((e: unknown) => {
            if (gen === liveGen) errors = { ...errors, stats: errText(e) };
          }),
      );
    if (offered("get_brain_health"))
      jobs.push(
        read("get_brain_health")
          .then((t) => {
            if (gen === liveGen) health = parseBrainHealth(t);
          })
          .catch((e: unknown) => {
            if (gen === liveGen) errors = { ...errors, health: errText(e) };
          }),
      );
    await Promise.all(jobs);
    if (gen !== liveGen) return;
    loadedAt = Date.now();
    if (tab === "pages") void loadPages();
    if (tab === "ingest") void loadIngest();
  }

  async function loadPages(): Promise<void> {
    if (!has("list_pages")) return;
    try {
      pages = parsePages(await read("list_pages", { limit: 50, sort: "updated_desc" }));
      if (pages === null) errors = { ...errors, pages: "Unexpected response from list_pages." };
    } catch (e) {
      errors = { ...errors, pages: errText(e) };
    }
  }

  async function loadIngest(): Promise<void> {
    if (!has("get_ingest_log")) return;
    try {
      ingest = parseIngestLog(await read("get_ingest_log", { limit: 50 }));
      if (ingest === null) errors = { ...errors, ingest: "Unexpected response from get_ingest_log." };
    } catch (e) {
      errors = { ...errors, ingest: errText(e) };
    }
  }

  function pick(t: Tab): void {
    tab = t;
    if (t === "pages" && pages === null) void loadPages();
    if (t === "ingest" && ingest === null) void loadIngest();
  }

  async function reconnect(): Promise<void> {
    if (!b) return;
    try {
      await track(connectBrain(b.id));
      onChanged();
      await loadLive();
    } catch (e) {
      liveError = errText(e);
    }
  }

  onMount(() => {
    void checkDashboardStatus();
    void loadPublic();
    void loadLive();
  });

  const maxType = $derived(Math.max(1, ...(stats?.byType.map((t) => t.count) ?? [1])));
  const totalTypes = $derived(stats?.byType.reduce((a, t) => a + t.count, 0) ?? 0);
  const pct = (v: number | null): string => (v === null ? "—" : `${Math.round(v * 100)}%`);
  const fmt = (v: number | null | undefined): string => (v === null || v === undefined ? "—" : v.toLocaleString("en-US"));

  const shownPages = $derived.by(() => {
    const list = pages ?? [];
    const q = pagesFilter.trim().toLowerCase();
    if (!q) return list;
    return list.filter(
      (p) =>
        p.slug.toLowerCase().includes(q) ||
        p.title.toLowerCase().includes(q) ||
        (p.type ?? "").toLowerCase().includes(q),
    );
  });

  const shownTools = $derived.by(() => {
    const list = tools ?? [];
    const q = toolsFilter.trim().toLowerCase();
    if (!q) return list;
    return list.filter(
      (t) => t.name.toLowerCase().includes(q) || (t.description ?? "").toLowerCase().includes(q),
    );
  });
</script>

<div class="cc" data-testid="brain-cc">
  <!-- Compact header bar -->
  <header class="cc-head">
    <div class="cc-title-row">
      <h2 class="cc-name">{entry.name}</h2>
      {#if b}
        <span class="chip {b.health}" title="Lattice MCP connection">{b.health}</span>
      {:else}
        <span class="chip muted">not in Lattice</span>
      {/if}
      {#if publicInfo?.health}
        <span class="chip {publicInfo.health.status === 'ok' ? 'connected' : 'error'}" title="public /health">
          /health {publicInfo.health.status}
        </span>
      {/if}
      {#if identity?.version}<span class="chip mono">v{identity.version}</span>{/if}
      {#if identity?.updateAvailable}<span class="chip warn">update {identity.latestVersion ?? "available"}</span>{/if}

      <span class="spacer"></span>

      {#if b}
        <div class="surface-switch" role="tablist" aria-label="Brain view mode">
          <button
            type="button"
            role="tab"
            class:active={surface === "dashboard"}
            aria-selected={surface === "dashboard"}
            onclick={() => (surface = "dashboard")}
            data-testid="brain-mode-dashboard"
          >
            Control Center{#if ccConfigured}<span class="dot ok mini-dot"></span>{/if}
          </button>
          <button
            type="button"
            role="tab"
            class:active={surface === "mcp"}
            aria-selected={surface === "mcp"}
            onclick={() => (surface = "mcp")}
            data-testid="brain-mode-mcp"
          >
            MCP Direct
          </button>
        </div>
      {/if}

      <button type="button" class="btn" class:active={showConfig} onclick={() => (showConfig = !showConfig)}>
        {showConfig ? "Hide config" : "Config"}
      </button>
      {#if b}
        <button type="button" class="btn" onclick={() => onEdit(b)} data-testid="brain-edit">Edit</button>
      {:else if !blocker}
        <button type="button" class="btn primary" onclick={onAdd} data-testid="brain-add-fleet">Add to Lattice</button>
      {/if}
    </div>

    <div class="cc-sub-row">
      <span class="cc-endpoint">{entry.endpoint}</span>
      {#if entry.fleets.length > 0}
        <span class="cc-fleets-inline">
          {#each entry.fleets as f (f.fleet)}
            <span class="fleet-pill" title={`${f.local ? "Local herd" : "Fleet"} ${f.fleet} as "${f.brainName}"`}>
              <span class="dot {f.reachable ? 'ok' : 'bad'}"></span>
              <strong>{f.fleet}</strong>
              {#if f.local}<span class="badge local">local</span>{/if}
              {#if f.required}<span class="badge gate">gate</span>{/if}
              {#if f.mcpConnected === true}<span class="badge ok">mcp ✓</span>
              {:else if f.mcpConnected === false}<span class="badge bad">mcp ✗</span>{/if}
            </span>
          {/each}
        </span>
      {/if}
    </div>
  </header>

  <!-- Config card: expanded automatically if unconfigured, disabled, or missing credentials -->
  {#if showConfig || !b || !canRead}
    <section class="card">
      <div class="card-head">
        <h4>Configuration & fleets</h4>
        <span class="spacer"></span>
        {#if b && canRead}
          <button type="button" class="btn" onclick={() => (showConfig = false)}>Collapse</button>
        {/if}
      </div>
      <dl class="kv">
        <dt>In Lattice</dt>
        <dd>
          {#if b}yes · {b.transport} · {b.enabled ? "enabled" : "disabled"}{#if b.allowPrivateNetwork} · private network allowed{/if}
          {:else if blocker}<span class="warn-text">can't be added as-is — {blocker}</span>
          {:else}no — add it to see live stats (read-only by default){/if}
        </dd>
        {#if b}
          <dt>Auth</dt>
          <dd>
            {b.auth}{#if b.auth !== "none"} · {b.hasCredential ? (b.auth === "oauth" ? "signed in (keychain)" : "token in keychain") : "no credential set"}{/if}
          </dd>
          <dt>Lattice scopes</dt>
          <dd>{b.scopes.join(", ") || "none"}</dd>
        {/if}
        <dt>Used by fleets</dt>
        <dd>
          {#if entry.fleets.length === 0}none
          {:else}
            <ul class="fleets">
              {#each entry.fleets as f (f.fleet)}
                <li>
                  <span class="dot {f.reachable ? 'ok' : 'bad'}"></span>
                  <strong>{f.fleet}</strong>
                  {#if f.local}<span class="badge local">local</span>{/if}
                  <span class="muted">as “{f.brainName}” · {f.reachable ? (f.local ? "reachable locally" : "reachable from VPS") : (f.local ? "unreachable locally" : "unreachable from VPS")}</span>
                  {#if f.required}<span class="badge gate" title="the fleet refuses to start until this brain answers">gate</span>{/if}
                  {#if f.mcpConnected === true}<span class="badge ok">mcp ✓</span>{:else if f.mcpConnected === false}<span class="badge bad">mcp ✗</span>{/if}
                </li>
              {/each}
            </ul>
          {/if}
        </dd>
        {#if publicInfo}
          <dt>Server</dt>
          <dd>
            {#if publicInfo.health}{publicInfo.health.version ?? "?"} · {publicInfo.health.engine ?? "?"}
            {:else}<span class="muted">unavailable{#if publicInfo.error} — {publicInfo.error}{/if}</span>{/if}
          </dd>
          {#if publicInfo.scopesSupported.length}
            <dt>Scopes offered</dt>
            <dd class="mono small">{publicInfo.scopesSupported.join(" · ")}</dd>
          {/if}
        {/if}
      </dl>
    </section>
  {/if}

  <!-- CONTROL CENTER DASHBOARD SURFACE (LCC-30) -->
  {#if b && surface === "dashboard"}
    <section data-testid="brain-dashboard">
      <DashboardPanel brainId={b.id} />
    </section>
  {/if}

  <!-- DIRECT MCP SURFACE -->
  {#if surface === "mcp"}
    {#if b && !canRead}
      <section class="card callout">
        <h4>No live MCP data yet</h4>
        {#if !b.scopes.includes("read")}
          <p>This brain isn't configured with the <em>read</em> scope in Lattice. Edit it to enable reads.</p>
        {:else if !b.enabled}
          <p>This brain is disabled. Edit it to enable.</p>
        {:else if b.auth === "oauth"}
          <p>This brain uses OAuth. Use <strong>Sign in</strong> under Configuration; the brain's owner approves the sign-in on the brain's own dashboard.</p>
        {:else}
          <p>
            Lattice needs its own read credential for this brain (one per client — don't reuse another
            client's). Issue a <em>read</em>-scoped credential for a client named “lattice” on the brain,
            then use <strong>Edit</strong> to paste it — it's stored only in the macOS keychain.
          </p>
        {/if}
      </section>
    {/if}

    {#if canRead}
      {#if liveError}
        <div class="banner err">
          <span>{liveError}</span>
          <button type="button" class="btn" onclick={() => void reconnect()}>Reconnect</button>
        </div>
      {/if}

      <!-- KPI tiles -->
      <div class="tiles" data-testid="brain-tiles">
        <div class="tile"><span class="tile-v">{fmt(identity?.pageCount ?? stats?.totalPages)}</span><span class="tile-l">pages</span></div>
        <div class="tile"><span class="tile-v">{fmt(identity?.chunkCount)}</span><span class="tile-l">chunks</span></div>
        <div class="tile"><span class="tile-v">{pct(stats?.coverage ?? null)}</span><span class="tile-l">typed coverage</span></div>
        <div class="tile"><span class="tile-v">{fmt(stats?.byType.length)}</span><span class="tile-l">page types</span></div>
        {#if health}
          <div class="tile"><span class="tile-v">{health.status ?? "—"}</span><span class="tile-l">health</span></div>
        {/if}
        <div class="tile"><span class="tile-v small">{identity?.version ?? "—"}</span><span class="tile-l">version</span></div>
      </div>

      <div class="tabs" role="tablist">
        {#each [["overview", "Overview"], ["pages", "Recent pages"], ["ingest", "Ingest log"], ["health", "Health"], ["tools", "Tools"]] as [id, label] (id)}
          <button type="button" role="tab" class="tab" class:active={tab === id} aria-selected={tab === id} onclick={() => pick(id as Tab)}>{label}</button>
        {/each}
        <span class="spacer"></span>
        {#if loadedAt}<span class="muted small">loaded {relTime(new Date(loadedAt).toISOString())}</span>{/if}
        <button type="button" class="btn" onclick={() => void loadLive()} title="Re-read from the brain">Re-read</button>
      </div>

      <section class="card panel" data-testid="brain-panel-{tab}">
        {#if tab === "overview"}
          {#if errors.identity}<p class="err-text">identity: {errors.identity}</p>{/if}
          {#if errors.stats}<p class="err-text">schema stats: {errors.stats}</p>{/if}
          {#if stats}
            <h4>Pages by type</h4>
            <ul class="bars" aria-label="Pages by type">
              {#each stats.byType as t (t.type)}
                {@const p = totalTypes ? Math.round((1000 * t.count) / totalTypes) / 10 : 0}
                <li class="bar-row" title={`${t.type}: ${t.count} page${t.count === 1 ? "" : "s"}`}>
                  <span class="bar-label">{t.type}</span>
                  <span class="bar-track"><span class="bar" style:width="{(t.count / maxType) * 100}%"></span></span>
                  <span class="bar-value">{fmt(t.count)} ({p}%)</span>
                </li>
              {/each}
            </ul>
            <dl class="kv small-kv">
              {#if stats.packIdentity}<dt>Schema pack</dt><dd class="mono">{stats.packIdentity}</dd>{/if}
              <dt>Sources</dt><dd>{stats.sources}</dd>
              <dt>Last sync</dt><dd>{identity?.lastSync ? relTime(identity.lastSync) : "—"}</dd>
            </dl>
          {:else if !tools}
            <p class="muted">Loading…</p>
          {:else if !has("schema_stats")}
            <p class="muted">This brain doesn't expose <code>schema_stats</code>.</p>
          {/if}
        {:else if tab === "pages"}
          {#if !has("list_pages")}<p class="muted">This brain doesn't expose <code>list_pages</code>.</p>
          {:else if errors.pages}<p class="err-text">{errors.pages}</p>
          {:else if pages === null}<p class="muted">Loading…</p>
          {:else if pages.length === 0}<p class="muted">No pages.</p>
          {:else}
            <div class="panel-bar">
              <input type="text" class="filter-input" bind:value={pagesFilter} placeholder="filter loaded pages by slug, title or type…" />
              <span class="muted small">{shownPages.length} of {pages.length} rows</span>
            </div>
            <table class="tbl">
              <thead><tr><th>Slug</th><th>Title</th><th>Type</th><th>Updated</th></tr></thead>
              <tbody>
                {#each shownPages as p (p.slug)}
                  <tr>
                    <td class="mono small accent">{p.slug}</td>
                    <td>{p.title}</td>
                    <td>{#if p.type}<span class="pill-badge">{p.type}</span>{:else}—{/if}</td>
                    <td class="nowrap muted">{relTime(p.updatedAt)}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          {/if}
        {:else if tab === "ingest"}
          {#if !has("get_ingest_log")}<p class="muted">This brain doesn't expose <code>get_ingest_log</code>.</p>
          {:else if errors.ingest}<p class="err-text">{errors.ingest}</p>
          {:else if ingest === null}<p class="muted">Loading…</p>
          {:else if ingest.length === 0}<p class="muted">The ingest log is empty.</p>
          {:else}
            <ul class="log">
              {#each ingest as r, i (i)}
                <li><span class="nowrap muted mono">{relTime(r.at)}</span> {r.summary}</li>
              {/each}
            </ul>
          {/if}
        {:else if tab === "health"}
          {#if !has("get_brain_health")}
            <p class="muted">This brain doesn't expose <code>get_brain_health</code> to non-admin clients{publicInfo?.health ? ` — its public /health reports “${publicInfo.health.status}”` : ""}.</p>
          {:else if errors.health}<p class="err-text">{errors.health}</p>
          {:else if !health}<p class="muted">Loading…</p>
          {:else}
            <table class="tbl">
              <thead><tr><th>Check</th><th>Band</th><th>Detail</th></tr></thead>
              <tbody>
                {#each health.rows as r (r.label)}
                  <tr>
                    <td>{r.label}</td>
                    <td><span class="dot {r.tone === 'warn' ? 'warn' : r.tone === 'bad' ? 'bad' : r.tone === 'ok' ? 'ok' : ''}"></span> {r.band}</td>
                    <td class="muted">{r.detail ?? ""}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          {/if}
        {:else if tab === "tools"}
          {#if !tools}<p class="muted">Loading…</p>
          {:else}
            <div class="panel-bar">
              <input type="text" class="filter-input" bind:value={toolsFilter} placeholder="filter MCP tools by name or description…" />
              <span class="muted small">{shownTools.length} of {tools.length} tools</span>
            </div>
            <table class="tbl">
              <thead><tr><th>Tool</th><th>Hint</th><th>Description</th></tr></thead>
              <tbody>
                {#each shownTools as t (t.name)}
                  <tr>
                    <td class="mono small nowrap">{t.name}</td>
                    <td class="nowrap">{#if t.readOnlyHint}<span class="badge ok">read-only</span>{/if}</td>
                    <td class="muted small">{t.description ? t.description.slice(0, 160) : "—"}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          {/if}
        {/if}
      </section>
    {/if}
  {/if}
</div>

<style>
  .cc {
    padding: 16px 20px 28px;
    display: flex;
    flex-direction: column;
    gap: 14px;
    max-width: 1360px;
    margin: 0 auto;
    color: var(--fg);
  }
  .cc-head {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .cc-title-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .cc-name {
    margin: 0;
    font-size: 20px;
    font-weight: 600;
  }
  .cc-sub-row {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .cc-endpoint {
    font-family: var(--font-mono);
    font-size: 11.5px;
    color: var(--fg-dim);
    word-break: break-all;
  }
  .cc-fleets-inline {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .fleet-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 8px;
    border-radius: 999px;
    background: var(--bg-side);
    border: 1px solid var(--border);
    font-size: 11.5px;
  }
  .surface-switch {
    display: inline-flex;
    background: var(--panel-elev);
    border: 1px solid var(--border);
    border-radius: 7px;
    padding: 2px;
    gap: 2px;
  }
  .surface-switch button {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font: inherit;
    font-size: 12px;
    padding: 4px 10px;
    border: 0;
    border-radius: 5px;
    background: none;
    color: var(--fg-dim);
    cursor: pointer;
  }
  .surface-switch button.active {
    background: var(--bg-side);
    color: var(--fg);
    font-weight: 600;
  }
  .mini-dot {
    width: 6px;
    height: 6px;
  }
  .card {
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 14px 16px;
    background: var(--bg-side);
  }
  .card-head {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 8px;
  }
  h4 {
    margin: 0 0 8px;
    font-size: 12px;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--fg-dim);
  }
  .card-head h4 {
    margin: 0;
  }
  .callout p {
    margin: 4px 0 0;
    font-size: 13px;
    line-height: 1.45;
    color: var(--fg-dim);
  }
  .spacer {
    flex: 1;
  }
  .kv {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 5px 14px;
    margin: 0;
    font-size: 13px;
  }
  .kv dt {
    color: var(--fg-dim);
  }
  .kv dd {
    margin: 0;
    min-width: 0;
  }
  .small-kv {
    margin-top: 14px;
    font-size: 12.5px;
  }
  .fleets {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .fleets li {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .muted {
    color: var(--fg-dim);
  }
  .small {
    font-size: 12px;
  }
  .mono {
    font-family: var(--font-mono);
  }
  .accent {
    color: var(--accent);
  }
  .nowrap {
    white-space: nowrap;
  }
  .warn-text {
    color: var(--warn);
  }
  .err-text {
    color: var(--danger);
    font-size: 13px;
  }
  .btn {
    font: inherit;
    font-size: 12px;
    padding: 4px 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--panel-elev);
    color: var(--fg);
    cursor: pointer;
  }
  .btn:hover,
  .btn.active {
    border-color: var(--accent);
    color: var(--accent);
  }
  .btn.primary {
    border-color: var(--accent);
    background: var(--accent);
    color: var(--bg);
    font-weight: 600;
  }
  .chip {
    font-size: 11px;
    padding: 1px 8px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--panel-elev);
    color: var(--fg-dim);
  }
  .chip.connected {
    color: var(--ok);
    border-color: var(--ok);
  }
  .chip.authRequired,
  .chip.connecting,
  .chip.warn {
    color: var(--warn);
    border-color: var(--warn);
  }
  .chip.offline,
  .chip.error {
    color: var(--danger);
    border-color: var(--danger);
  }
  .badge {
    font-size: 10px;
    padding: 0 6px;
    border-radius: 999px;
    border: 1px solid currentColor;
  }
  .badge.gate {
    color: var(--warn);
  }
  .badge.local {
    color: var(--accent);
  }
  .badge.ok {
    color: var(--ok);
  }
  .badge.bad {
    color: var(--danger);
  }
  .pill-badge {
    font-size: 10.5px;
    text-transform: uppercase;
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--panel-elev);
    border: 1px solid var(--border);
    color: var(--fg-dim);
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    display: inline-block;
    background: var(--fg-dim);
    flex: 0 0 auto;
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
  .banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 8px 12px;
    border-radius: 8px;
    font-size: 13px;
    border: 1px solid var(--danger);
    background: var(--panel-elev);
  }
  .banner.err {
    color: var(--danger);
  }
  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(134px, 1fr));
    gap: 10px;
  }
  .tile {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--bg-side);
  }
  .tile-v {
    font-size: 21px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .tile-v.small {
    font-size: 14px;
    font-family: var(--font-mono);
  }
  .tile-l {
    font-size: 12px;
    color: var(--fg-dim);
  }
  .tabs {
    display: flex;
    align-items: center;
    gap: 4px;
    border-bottom: 1px solid var(--border);
  }
  .tab {
    font: inherit;
    font-size: 13px;
    padding: 8px 12px;
    border: 0;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--fg-dim);
    cursor: pointer;
  }
  .tab:hover {
    color: var(--fg);
  }
  .tab.active {
    color: var(--fg);
    border-bottom-color: var(--accent);
    font-weight: 600;
  }
  .panel {
    min-height: 120px;
  }
  .panel-bar {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-bottom: 10px;
  }
  .filter-input {
    flex: 1;
    min-width: 0;
    background: var(--panel-elev);
    color: var(--fg);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 6px 10px;
    font: inherit;
    font-size: 12.5px;
  }
  .bars {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-width: 620px;
  }
  .bar-row {
    display: grid;
    grid-template-columns: 120px minmax(0, 1fr) 86px;
    align-items: center;
    gap: 10px;
    font-size: 12.5px;
  }
  .bar-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .bar-track {
    height: 10px;
    display: block;
    background: var(--panel-elev);
    border-radius: 3px;
    overflow: hidden;
  }
  .bar {
    display: block;
    height: 100%;
    min-width: 2px;
    background: var(--accent);
    border-radius: 3px;
  }
  .bar-value {
    font-variant-numeric: tabular-nums;
    color: var(--fg-dim);
    text-align: right;
    white-space: nowrap;
  }
  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: 12.5px;
  }
  .tbl th,
  .tbl td {
    text-align: left;
    padding: 6px 8px;
    border-bottom: 1px solid var(--border);
    vertical-align: top;
  }
  .tbl th {
    font-size: 12px;
    color: var(--fg-dim);
    font-weight: 500;
  }
  .tbl tbody tr:hover td {
    background: var(--row-hover);
  }
  .log {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 12.5px;
  }
  code {
    font-family: var(--font-mono);
    font-size: 12px;
  }
</style>
