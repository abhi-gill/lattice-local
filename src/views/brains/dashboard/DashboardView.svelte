<script lang="ts">
  // One brain's control-center dashboard (LCC-30, modular tabbed layout).
  // Brain tab aesthetic). Paints from the cache first; Refresh reads the control center. A failed
  // read keeps the last good value marked with the error; never-read sections say "not read yet";
  // missing routes say "not available on this control center". Text interpolation only.
  import { onMount } from "svelte";
  import {
    ageText,
    asDashboardError,
    buildTrend,
    CHART_H,
    CHART_W,
    describeError,
    extractDashboardImprovements,
    extractHealthDetail,
    extractKpiTiles,
    extractLintSummary,
    extractOverviewMeta,
    extractPagesBreakdown,
    extractSources,
    extractTokens,
    fmtDashTs,
    LIST_TITLES,
    listColumns,
    motionAllowed,
    pageLabel,
    prevOffset,
    rowText,
    sectionViews,
    trendSummary,
    usageView,
    type DashTab,
  } from "./dashboard-model";
  import {
    LIST_KINDS,
    WINDOWS,
    type DashboardSnapshot,
    type DashboardSource,
    type DashPoint,
    type Days,
    type ListKind,
    type ListPage,
  } from "./dashboard-types";

  let {
    source,
    brainId,
    now = () => Date.now() / 1000,
    reducedMotion = !motionAllowed(),
  }: { source: DashboardSource; brainId: string; now?: () => number; reducedMotion?: boolean } = $props();

  let snap = $state<DashboardSnapshot | null>(null);
  let loadError = $state<string | null>(null);
  let busy = $state(false);
  let days = $state<Days>(28);
  let points = $state<Record<string, DashPoint[]>>({});
  let pointsError = $state<string | null>(null);
  let kind = $state<ListKind>("pages");
  let page = $state<ListPage | null>(null);
  let listError = $state<string | null>(null);
  let listBusy = $state(false);
  let listFilter = $state("");
  let activeTab = $state<DashTab>("pages");

  const at = $derived(snap ? snap.now : now());
  const views = $derived(snap ? sectionViews(snap) : []);
  const metrics = $derived(snap ? snap.metrics.filter((m) => m.startsWith("health.")) : []);
  const usage = $derived(snap ? snap.sections.filter((s) => s.name.startsWith("usage_")) : []);

  const meta = $derived(snap ? extractOverviewMeta(snap) : null);
  const kpiTiles = $derived(snap ? extractKpiTiles(snap) : []);
  const improvements = $derived(snap ? extractDashboardImprovements(snap) : []);
  const pagesBreakdown = $derived(snap ? extractPagesBreakdown(snap) : null);
  const healthDetail = $derived(snap ? extractHealthDetail(snap) : null);
  const tokensData = $derived(snap ? extractTokens(snap) : null);
  const lintSummary = $derived(snap ? extractLintSummary(snap) : null);
  const sourcesList = $derived(snap ? extractSources(snap) : []);

  const maxTypeCount = $derived(Math.max(1, ...(pagesBreakdown?.byType.map((t) => t.count) ?? [1])));
  const cols = $derived(page ? listColumns(page.kind, page.rows) : []);
  const filteredRows = $derived.by(() => {
    if (!page) return [];
    const q = listFilter.trim().toLowerCase();
    if (!q) return page.rows;
    return page.rows.filter((r) =>
      Object.values(r).some((v) =>
        (Array.isArray(v) ? v.join(" ") : String(v)).toLowerCase().includes(q),
      ),
    );
  });

  const fmt = (n: number | null | undefined): string => (n === null || n === undefined ? "—" : n.toLocaleString("en-US"));
  const pct = (v: number | null | undefined): string =>
    v === null || v === undefined ? "—" : `${Math.round(v * 1000) / 10}%`;

  async function loadPoints(): Promise<void> {
    if (!snap) return;
    const wanted = snap.metrics.filter((m) => m.startsWith("health."));
    pointsError = null;
    for (const m of wanted) {
      try {
        points[m] = await source.history(brainId, m, days);
      } catch (e) {
        pointsError = describeError(asDashboardError(e));
      }
    }
  }

  async function load(refresh: boolean): Promise<void> {
    busy = true;
    try {
      snap = await (refresh ? source.refresh(brainId) : source.get(brainId));
      loadError = null;
      await loadPoints();
    } catch (e) {
      loadError = describeError(asDashboardError(e));
    } finally {
      busy = false;
    }
  }

  async function setDays(d: Days): Promise<void> {
    days = d;
    await loadPoints();
  }

  async function openList(k: ListKind, offset: number): Promise<void> {
    listBusy = true;
    try {
      const p = await source.list(brainId, k, offset);
      if (k !== kind && page && page.kind !== k) page = null;
      page = p;
      listError = null;
    } catch (e) {
      listError = describeError(asDashboardError(e));
    } finally {
      listBusy = false;
    }
  }

  function pickKind(k: ListKind): void {
    kind = k;
    page = null;
    listError = null;
    listFilter = "";
    void openList(k, 0);
  }

  function goTab(t: DashTab, listK?: ListKind): void {
    activeTab = t;
    if (listK && listK !== kind) pickKind(listK);
  }

  onMount(() => {
    void load(false);
    void openList(kind, 0);
  });

  const tabs: Array<[DashTab, string]> = [
    ["pages", "Pages & Lists"],
    ["health", "Health"],
    ["tokens", "Tokens"],
    ["usage", "Usage"],
    ["sections", "All Sections"],
  ];
</script>

<div class="dash" data-testid="dashboard" data-reduced-motion={reducedMotion ? "1" : "0"}>
  <!-- Header row -->
  <header class="dash-head">
    <div class="dash-head-left">
      <h2 class="dash-title-h2">Brain</h2>
      {#if meta}
        <span class="dash-meta">
          {#if meta.tokenName}{meta.tokenName} · {/if}
          read {ageText(meta.readAt, at)}{#if meta.tookMs !== null} in {fmt(meta.tookMs)} ms{/if} · {meta.status ?? "ok"}
        </span>
      {/if}
    </div>
    <button type="button" class="dash-btn" data-testid="dash-refresh" disabled={busy} onclick={() => load(true)}>
      {busy ? "Reading…" : "Re-read"}
    </button>
  </header>

  {#if loadError}
    <p class="dash-banner err" role="alert" data-testid="dash-load-error">{loadError} Showing what was read before.</p>
  {/if}
  {#if !snap && !loadError}
    <p class="dash-note" data-testid="dash-loading">Reading the cache…</p>
  {/if}

  <!-- KPI Stat Tiles Strip -->
  {#if kpiTiles.length > 0}
    <div class="dash-stats" data-testid="dash-kpi-tiles">
      {#each kpiTiles as t (t.id)}
        <button
          type="button"
          class="dash-stat tone-{t.tone}"
          onclick={() => {
            if (t.id === "links") goTab("pages", "links");
            else if (t.id === "tags") goTab("pages", "tags");
            else if (t.id === "timeline") goTab("pages", "timeline");
            else if (t.id === "facts") goTab("pages", "facts");
            else if (t.id === "pages") goTab("pages", "pages");
            else goTab(t.tab);
          }}
        >
          <div class="stat-n">{t.value}</div>
          <div class="stat-l">{t.label}</div>
          {#if t.sub}<div class="stat-sub">{t.sub}</div>{/if}
        </button>
      {/each}
    </div>
  {/if}

  <!-- Areas to Improve card -->
  {#if snap}
    <section class="dash-card dash-improve" aria-label="Areas to improve">
      <h3 class="dash-h3">Areas to improve</h3>
      {#if improvements.length === 0}
        <p class="dash-note">Nothing stands out in what was read.</p>
      {:else}
        <ol class="improve-list">
          {#each improvements.slice(0, 7) as item (item.title + item.why)}
            <li>
              <strong>{item.title}</strong>
              <span class="dash-muted"> {item.why} </span>
              <button type="button" class="dash-jump" onclick={() => goTab(item.tab)}>→ {item.tabLabel}</button>
            </li>
          {/each}
        </ol>
      {/if}
    </section>
  {/if}

  <!-- Underline Sub-Tab Bar -->
  <div class="dash-tabs" role="tablist" aria-label="Control center sections">
    {#each tabs as [id, label] (id)}
      <button
        type="button"
        role="tab"
        class="dash-tab"
        class:active={activeTab === id}
        aria-selected={activeTab === id}
        onclick={() => goTab(id)}
      >
        {label}
      </button>
    {/each}
  </div>

  <!-- TAB 1: PAGES & LISTS -->
  <div class="dash-pane" hidden={activeTab !== "pages"}>
    {#if pagesBreakdown}
      <div class="dash-two">
        <div class="dash-card">
          <h3 class="dash-h3">Pages by type</h3>
          {#if pagesBreakdown.byType.length === 0}
            <p class="dash-note">No page type breakdown reported.</p>
          {:else}
            <div class="bars">
              {#each pagesBreakdown.byType as t (t.type)}
                <div class="bar-row">
                  <div class="bar-label" title={t.type}>{t.type}</div>
                  <svg class="bar-svg" viewBox="0 0 100 10" preserveAspectRatio="none" role="img" aria-label={`${t.type}: ${t.count}`}>
                    <rect class="bar-fill" x="0" y="0" height="10" rx="1.5" width={Math.max(1.5, (100 * t.count) / maxTypeCount)} />
                  </svg>
                  <div class="bar-n">{fmt(t.count)} ({t.pct}%)</div>
                </div>
              {/each}
            </div>
          {/if}
          {#if healthDetail}
            <p class="dash-note dash-mt-sm">
              Stale pages: {fmt(healthDetail.stalePages)} · linkable pages: {fmt(healthDetail.linkablePageCount)} · entity pages: {fmt(healthDetail.entityPageCount)}
            </p>
          {/if}
        </div>

        <div class="dash-card">
          <h3 class="dash-h3">Brain counts & embeddings</h3>
          <dl class="dash-kv">
            <dt>pages</dt><dd>{fmt(pagesBreakdown.counts.pages)}</dd>
            <dt>chunks</dt><dd>{fmt(pagesBreakdown.counts.chunks)}</dd>
            <dt>embedded chunks</dt><dd>{fmt(pagesBreakdown.counts.embedded)}</dd>
            <dt>links</dt><dd>{fmt(pagesBreakdown.counts.links)}</dd>
            <dt>tags</dt><dd>{fmt(pagesBreakdown.counts.tags)}</dd>
            <dt>timeline entries</dt><dd>{fmt(pagesBreakdown.counts.timeline)}</dd>
          </dl>
          {#if pagesBreakdown.counts.chunks && pagesBreakdown.counts.embedded !== null}
            {@const embPct = Math.min(100, Math.round((1000 * pagesBreakdown.counts.embedded) / pagesBreakdown.counts.chunks) / 10)}
            <div class="dash-mt">
              <div class="bar-row">
                <div class="bar-label">embedded</div>
                <svg class="bar-svg" viewBox="0 0 100 10" preserveAspectRatio="none" role="img" aria-label={`Embedded: ${embPct}%`}>
                  <rect class="bar-track" x="0" y="0" width="100" height="10" rx="1.5" />
                  <rect class="bar-fill ok" x="0" y="0" height="10" rx="1.5" width={embPct} />
                </svg>
                <div class="bar-n">{embPct}%</div>
              </div>
            </div>
          {/if}
        </div>
      </div>
    {/if}

    <!-- Lists explorer -->
    <section class="dash-card" aria-label="Lists" data-testid="dash-lists">
      <div class="dash-toolbar">
        <div class="dash-seg" role="group" aria-label="List">
          {#each LIST_KINDS as k (k)}
            <button
              type="button"
              class:on={kind === k}
              aria-pressed={kind === k}
              data-testid="dash-list-{k}"
              onclick={() => pickKind(k)}
            >
              {LIST_TITLES[k]}
            </button>
          {/each}
        </div>
        <input
          type="text"
          class="dash-input"
          bind:value={listFilter}
          placeholder={`filter loaded ${LIST_TITLES[kind].toLowerCase()}…`}
        />
        <div class="dash-pager">
          <button
            type="button"
            class="dash-btn small"
            data-testid="dash-prev"
            disabled={listBusy || !page || prevOffset(page) === null}
            onclick={() => openList(kind, prevOffset(page!) ?? 0)}
          >
            Previous
          </button>
          <button
            type="button"
            class="dash-btn small"
            data-testid="dash-next"
            disabled={listBusy || !page || page.next_offset === null}
            onclick={() => openList(kind, page!.next_offset ?? 0)}
          >
            Next
          </button>
        </div>
      </div>

      {#if listError}
        <p class="dash-banner err" role="alert" data-testid="dash-list-error">
          {listError}{page ? " Showing the page read before." : ""}
        </p>
      {/if}

      {#if page}
        <p class="dash-note dash-status" data-testid="dash-list-label">
          {pageLabel(page)}{page.brain_wide ? "" : " (a window of pages, not brain-wide)"}
        </p>
        {#if cols.length > 0 && filteredRows.length > 0}
          <div class="dash-list-head" style:--cols={cols.length}>
            {#each cols as c (c)}
              <span>{c.replace(/_/g, " ")}</span>
            {/each}
          </div>
        {/if}
        <ul class="dash-rows" data-testid="dash-list-rows">
          {#each filteredRows as r, i (i)}
            <li class="dash-row-item" style:--cols={Math.max(1, cols.length)}>
              {#if cols.length > 0}
                {#each cols as c (c)}
                  {@const v = r[c]}
                  <span class="cell" class:mono={c === "slug" || c === "from" || c === "to" || c === "entity" || c === "date" || c === "updated_at"} class:accent={c === "slug" || c === "from" || c === "to" || c === "entity"}>
                    {#if c === "type" && typeof v === "string" && v}
                      <span class="pill-badge">{v}</span>
                    {:else if c === "tag" && typeof v === "string" && v}
                      <span class="pill-tag">{v}</span>
                    {:else if c === "tags" && Array.isArray(v)}
                      {#each v as tg (String(tg))}
                        <span class="pill-tag">{String(tg)}</span>
                      {/each}
                    {:else if c === "updated_at" && typeof v === "string"}
                      {fmtDashTs(v)}
                    {:else if Array.isArray(v)}
                      {v.join(", ")}
                    {:else if v !== undefined && v !== null}
                      {String(v)}
                    {:else}
                      —
                    {/if}
                  </span>
                {/each}
              {:else}
                {#each rowText(r) as f (f.label)}
                  <span class="f"><span class="k">{f.label}</span> {f.value}</span>
                {/each}
              {/if}
            </li>
          {/each}
        </ul>
      {:else if !listError}
        <p class="dash-note" data-testid="dash-list-none">{listBusy ? "Reading…" : "Not read yet."}</p>
      {/if}
    </section>
  </div>

  <!-- TAB 2: HEALTH & TRENDS -->
  <div class="dash-pane" hidden={activeTab !== "health"}>
    {#if healthDetail}
      <div class="dash-card">
        <div class="dash-two">
          <div>
            <h3 class="dash-h3">Brain score</h3>
            <div class="dash-big">{fmt(healthDetail.brainScore)}</div>
            <p class="dash-note">Brain score (GBrain, 0–100): the sum of the five parts beside it.</p>
            <dl class="dash-kv dash-mt-sm">
              <dt>embed coverage</dt><dd>{pct(healthDetail.embedCoverage)}</dd>
              <dt>missing embeddings</dt><dd>{fmt(healthDetail.missingEmbeddings)}</dd>
              <dt>stale pages</dt><dd>{fmt(healthDetail.stalePages)}</dd>
              <dt>orphan pages</dt>
              <dd>
                {fmt(healthDetail.orphanPages)}{healthDetail.linkablePageCount !== null ? ` of ${fmt(healthDetail.linkablePageCount)} linkable` : ""}
              </dd>
              <dt>dead links</dt><dd>{fmt(healthDetail.deadLinks)}</dd>
              <dt>entity link coverage</dt><dd>{pct(healthDetail.linkCoverage)}</dd>
              <dt>entity timeline coverage</dt><dd>{pct(healthDetail.timelineCoverage)}</dd>
            </dl>
          </div>
          <div>
            <h3 class="dash-h3">Score parts</h3>
            {#if healthDetail.components.length > 0}
              <div class="bars">
                {#each healthDetail.components as c (c.name)}
                  {@const ratio = c.max ? c.score / c.max : 0}
                  <div class="bar-row">
                    <div class="bar-label">{c.name}</div>
                    <svg class="bar-svg" viewBox="0 0 100 10" preserveAspectRatio="none" role="img" aria-label={`${c.name}: ${c.score} of ${c.max}`}>
                      <rect class="bar-track" x="0" y="0" width="100" height="10" rx="1.5" />
                      <rect
                        class="bar-fill"
                        class:ok={c.score >= c.max}
                        class:warn={ratio < 0.5}
                        x="0"
                        y="0"
                        height="10"
                        rx="1.5"
                        width={Math.min(100, Math.max(0, ratio * 100))}
                      />
                    </svg>
                    <div class="bar-n">{c.score} / {c.max}</div>
                  </div>
                {/each}
              </div>
            {:else}
              <p class="dash-note">Score component breakdown not reported.</p>
            {/if}

            {#if sourcesList.length > 0}
              <h3 class="dash-h3 dash-mt">Sources</h3>
              <dl class="dash-kv">
                {#each sourcesList as src (src.name)}
                  <dt class="mono">{src.name}</dt>
                  <dd>{fmt(src.pageCount)} pages{src.federated ? " · federated" : ""}</dd>
                {/each}
              </dl>
            {/if}

            {#if lintSummary}
              <h3 class="dash-h3 dash-mt">Schema lint</h3>
              <p class="dash-note">
                {lintSummary.ok ? "ok" : `${lintSummary.errors} errors`} · {lintSummary.warnings} warning{lintSummary.warnings === 1 ? "" : "s"}
              </p>
              {#if lintSummary.warningsByType.length > 0}
                <div class="bars dash-mt-sm">
                  {#each lintSummary.warningsByType.slice(0, 6) as w (w.type)}
                    <div class="bar-row">
                      <div class="bar-label">{w.type}</div>
                      <svg class="bar-svg" viewBox="0 0 100 10" preserveAspectRatio="none" role="img" aria-label={`${w.type}: ${w.count} warnings`}>
                        <rect class="bar-fill warn" x="0" y="0" height="10" rx="1.5" width={Math.max(2, (100 * w.count) / Math.max(1, lintSummary.warnings))} />
                      </svg>
                      <div class="bar-n">{fmt(w.count)}</div>
                    </div>
                  {/each}
                </div>
              {/if}
            {/if}
          </div>
        </div>
      </div>
    {/if}

    <!-- Trends over time (always rendered for tests, hidden when another tab is active) -->
    <section class="dash-card" aria-label="Trends" data-testid="dash-trends">
      <div class="dash-toolbar">
        <h3 class="dash-h3 dash-no-m">Brain score & health over time</h3>
        <div class="dash-seg" role="group" aria-label="Window">
          {#each WINDOWS as d (d)}
            <button
              type="button"
              class:on={days === d}
              aria-pressed={days === d}
              data-testid="dash-window-{d}"
              onclick={() => setDays(d)}
            >
              {d} days
            </button>
          {/each}
        </div>
      </div>
      {#if pointsError}
        <p class="dash-banner err" data-testid="dash-points-error">{pointsError} Showing the points read before.</p>
      {/if}
      {#if metrics.length === 0}
        <p class="dash-note" data-testid="dash-trend-none">No trend points read yet.</p>
      {:else}
        <div class="dash-trends-grid">
          {#each metrics as m (m)}
            {@const t = buildTrend(points[m] ?? [], days, at)}
            <figure
              class="dash-trend"
              class:featured={m === "health.brain_score"}
              data-testid="dash-trend-{m}"
              data-kind={t.kind}
            >
              <figcaption class="trend-cap">
                <span class="trend-name">{m.replace("health.", "").replace(/_/g, " ")}</span>
                {#if t.latest !== null}<span class="trend-val">{fmt(t.latest)}</span>{/if}
              </figcaption>
              {#if t.kind !== "none"}
                <svg
                  class="trend-svg"
                  viewBox="0 0 {CHART_W} {CHART_H}"
                  preserveAspectRatio="none"
                  role="img"
                  aria-label={trendSummary(t)}
                >
                  <line class="trend-grid" x1="0" x2={CHART_W} y1={CHART_H * 0.25} y2={CHART_H * 0.25} />
                  <line class="trend-grid" x1="0" x2={CHART_W} y1={CHART_H * 0.5} y2={CHART_H * 0.5} />
                  <line class="trend-grid" x1="0" x2={CHART_W} y1={CHART_H * 0.75} y2={CHART_H * 0.75} />
                  {#each t.paths as d, i (i)}
                    <path class="line" class:draw={!reducedMotion} {d} fill="none" stroke="currentColor" stroke-width="2" />
                  {/each}
                  {#each t.coords as c, i (i)}
                    <circle cx={c[0]} cy={c[1]} r="2.2" fill="currentColor" />
                  {/each}
                </svg>
              {/if}
              <p class="dash-note" data-testid="dash-trend-summary">{trendSummary(t)}</p>
            </figure>
          {/each}
        </div>
      {/if}
    </section>
  </div>

  <!-- TAB 3: TOKENS -->
  <div class="dash-pane" hidden={activeTab !== "tokens"}>
    <div class="dash-card">
      <div class="dash-toolbar">
        <h3 class="dash-h3 dash-no-m">Bearer tokens known to the brain</h3>
        {#if tokensData}
          <span class="pill-badge ok">{fmt(tokensData.active)} active</span>
          <span class="pill-badge">{fmt(tokensData.rows.length)} total</span>
        {/if}
      </div>
      {#if !tokensData || tokensData.rows.length === 0}
        <p class="dash-note">No token rows reported by this control center.</p>
      {:else}
        <table class="dash-tbl">
          <thead>
            <tr>
              <th>name</th>
              <th>status</th>
              <th>last used</th>
            </tr>
          </thead>
          <tbody>
            {#each tokensData.rows as tk, i (tk.name + ":" + i)}
              <tr>
                <td class="mono">{tk.name}</td>
                <td>
                  <span class="pill-badge" class:ok={tk.status.toLowerCase() === "active"}>{tk.status}</span>
                </td>
                <td class="mono dash-muted">{fmtDashTs(tk.lastUsed)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </div>
  </div>

  <!-- TAB 4: USAGE -->
  <div class="dash-pane" hidden={activeTab !== "usage"}>
    <section class="dash-card" aria-label="Usage" data-testid="dash-usage">
      <h3 class="dash-h3">Brain usage per token</h3>
      {#each usage as s (s.name)}
        {@const u = usageView(s)}
        <div class="usage-block">
          {#if u}
            <table class="dash-tbl" data-testid="dash-usage-{s.name}">
              <caption>
                {s.name.replace("usage_", "")} days · read {ageText(s.read_at, at)}{s.error ? `; newest read failed: ${s.error}` : ""}
              </caption>
              <thead>
                <tr>
                  <th>Token</th>
                  <th class="num">Calls</th>
                  <th class="num">Reads</th>
                  <th class="num">Errors</th>
                  <th>Last used</th>
                </tr>
              </thead>
              <tbody>
                {#each u.rows as r (r.name)}
                  <tr class:flagged={!!r.flag}>
                    <td class="mono">
                      {r.name}{#if r.flag} <span class="pill-badge warn">({r.flag})</span>{/if}
                    </td>
                    <td class="num">{r.calls}</td>
                    <td class="num">{r.reads}</td>
                    <td class="num" class:warn-txt={r.errors !== "0" && r.errors !== "—"}>{r.errors}</td>
                    <td class="mono dash-muted">{r.lastUsed}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          {:else}
            <p class="dash-note usage-empty" data-testid="dash-usage-{s.name}">
              <strong>{s.name.replace("usage_", "")} days:</strong>
              {s.state === "unavailable"
                ? " not available on this control center"
                : s.state === "error"
                  ? ` ${s.error ?? "the read failed"}`
                  : " not read yet"}
            </p>
          {/if}
        </div>
      {/each}
    </section>
  </div>

  <!-- TAB 5: ALL SECTIONS (cache freshness audit) -->
  <div class="dash-pane" hidden={activeTab !== "sections"}>
    <section aria-label="Sections">
      <ul class="dash-sections">
        {#each views as v (v.name)}
          <li class="dash-section badge-{v.badge}" data-testid="dash-section-{v.name}" data-badge={v.badge}>
            <div class="dash-title">
              <strong>{v.title}</strong>
              <span class="dash-badge" data-testid="dash-badge">
                {v.badge === "kept" ? "error, showing last good" : v.badge}
              </span>
            </div>
            <div class="dash-age" data-testid="dash-age">{v.age}</div>
            {#if v.note}<div class="dash-note" data-testid="dash-note">{v.note}</div>{/if}
            {#if v.facts.length > 0}
              <dl class="dash-facts">
                {#each v.facts as f (f.label)}
                  <dt>{f.label}</dt>
                  <dd>{f.value}</dd>
                {/each}
              </dl>
            {/if}
          </li>
        {/each}
      </ul>
    </section>
  </div>
</div>

<style>
  .dash {
    padding: 4px 0 20px;
    display: flex;
    flex-direction: column;
    gap: 14px;
    color: var(--fg);
  }
  .dash-pane[hidden] {
    display: none;
  }
  .dash-pane {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .dash-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }
  .dash-head-left {
    display: flex;
    align-items: baseline;
    gap: 10px;
    flex-wrap: wrap;
  }
  .dash-title-h2 {
    margin: 0;
    font-size: 18px;
    font-weight: 600;
  }
  .dash-meta {
    font-size: 12.5px;
    color: var(--fg-dim);
  }
  .dash-h3 {
    margin: 0 0 8px;
    font-size: 12px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--fg-dim);
  }
  .dash-no-m {
    margin: 0;
  }
  .dash-mt {
    margin-top: 16px;
  }
  .dash-mt-sm {
    margin-top: 8px;
  }
  .dash-big {
    font-size: 32px;
    font-weight: 600;
    line-height: 1.1;
    font-variant-numeric: tabular-nums;
  }
  .dash-card {
    background: var(--bg-side);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 14px 16px;
  }
  .dash-two {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 14px;
  }
  @media (max-width: 900px) {
    .dash-two {
      grid-template-columns: 1fr;
    }
  }
  .dash-btn {
    background: var(--panel-elev);
    color: var(--fg);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 5px 11px;
    font: inherit;
    font-size: 12.5px;
    cursor: pointer;
    white-space: nowrap;
  }
  .dash-btn.small {
    padding: 4px 9px;
    font-size: 12px;
  }
  .dash-btn:hover:not(:disabled) {
    border-color: var(--accent);
    color: var(--accent);
  }
  .dash-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .dash-banner {
    margin: 0;
    padding: 8px 12px;
    border-radius: 8px;
    border: 1px solid var(--warn);
    background: var(--panel-elev);
    font-size: 12.5px;
  }
  .dash-banner.err {
    border-color: var(--warn);
    color: var(--warn);
  }
  .dash-note,
  .dash-muted {
    margin: 2px 0;
    font-size: 12.5px;
    color: var(--fg-dim);
  }
  .dash-status {
    margin: 6px 0 8px;
  }

  /* KPI Stat Tiles */
  .dash-stats {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(134px, 1fr));
    gap: 10px;
  }
  .dash-stat {
    background: var(--bg-side);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 10px 12px;
    text-align: left;
    font: inherit;
    color: var(--fg);
    cursor: pointer;
  }
  .dash-stat:hover {
    border-color: var(--accent);
  }
  .dash-stat.tone-warn {
    border-color: var(--warn);
  }
  .dash-stat.tone-error {
    border-color: var(--danger);
  }
  .dash-stat.tone-error .stat-n {
    color: var(--danger);
  }
  .dash-stat.tone-muted {
    opacity: 0.78;
  }
  .stat-n {
    font-size: 21px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    line-height: 1.2;
  }
  .stat-l {
    color: var(--fg-dim);
    font-size: 12px;
    margin-top: 2px;
  }
  .stat-sub {
    color: var(--warn);
    font-size: 11px;
    margin-top: 2px;
  }

  /* Areas to improve */
  .improve-list {
    margin: 4px 0 0;
    padding-left: 20px;
    font-size: 13px;
    line-height: 1.5;
  }
  .improve-list li {
    margin: 3px 0;
  }
  .dash-jump {
    background: none;
    border: 0;
    padding: 0;
    font: inherit;
    color: var(--accent);
    cursor: pointer;
  }
  .dash-jump:hover {
    text-decoration: underline;
  }

  /* Underline Sub-Tabs */
  .dash-tabs {
    display: flex;
    gap: 4px;
    border-bottom: 1px solid var(--border);
    flex-wrap: wrap;
  }
  .dash-tab {
    background: none;
    color: var(--fg-dim);
    border: 0;
    border-bottom: 2px solid transparent;
    padding: 8px 12px;
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }
  .dash-tab:hover {
    color: var(--fg);
  }
  .dash-tab.active {
    color: var(--fg);
    border-bottom-color: var(--accent);
    font-weight: 600;
  }

  /* Horizontal SVG Bars */
  .bars {
    display: grid;
    grid-template-columns: minmax(90px, 36%) 1fr max-content;
    gap: 5px 10px;
    align-items: center;
    font-size: 12.5px;
  }
  .bar-row {
    display: contents;
  }
  .bar-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .bar-svg {
    width: 100%;
    height: 11px;
    display: block;
  }
  .bar-track {
    fill: var(--panel-elev);
  }
  .bar-fill {
    fill: var(--accent);
  }
  .bar-fill.ok {
    fill: var(--ok);
  }
  .bar-fill.warn {
    fill: var(--warn);
  }
  .bar-n {
    color: var(--fg-dim);
    font-variant-numeric: tabular-nums;
    text-align: right;
    white-space: nowrap;
  }

  /* Key-Value & Toolbar */
  .dash-kv {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 4px 14px;
    margin: 0;
    font-size: 12.5px;
  }
  .dash-kv dt {
    color: var(--fg-dim);
  }
  .dash-kv dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .dash-toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    margin-bottom: 8px;
  }
  .dash-seg {
    display: inline-flex;
    flex-wrap: wrap;
    background: var(--panel-elev);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 2px;
    gap: 2px;
  }
  .dash-seg button {
    background: none;
    border: 0;
    border-radius: 4px;
    padding: 4px 10px;
    color: var(--fg-dim);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .dash-seg button.on {
    background: var(--bg-side);
    color: var(--fg);
    font-weight: 600;
  }
  .dash-input {
    flex: 1 1 180px;
    min-width: 0;
    background: var(--panel-elev);
    color: var(--fg);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 6px 10px;
    font: inherit;
    font-size: 12.5px;
  }
  .dash-input:focus {
    outline: none;
    border-color: var(--accent);
  }
  .dash-pager {
    display: inline-flex;
    gap: 6px;
  }

  /* Structured List Rows (ul/li styled as table) */
  .dash-list-head {
    display: grid;
    grid-template-columns: repeat(var(--cols, 4), minmax(0, 1fr));
    gap: 8px;
    padding: 6px 8px;
    border-bottom: 1px solid var(--border);
    font-size: 11.5px;
    color: var(--fg-dim);
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }
  .dash-rows {
    list-style: none;
    margin: 0;
    padding: 0;
    font-size: 12.5px;
  }
  .dash-row-item {
    display: grid;
    grid-template-columns: repeat(var(--cols, 4), minmax(0, 1fr));
    gap: 8px;
    padding: 7px 8px;
    border-bottom: 1px solid var(--border);
    align-items: start;
  }
  .dash-row-item:hover {
    background: var(--row-hover);
  }
  .cell {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .cell.accent {
    color: var(--accent);
  }
  .mono {
    font-family: var(--font-mono);
    font-size: 12px;
  }
  .pill-badge {
    display: inline-block;
    font-size: 10.5px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--panel-elev);
    border: 1px solid var(--border);
    color: var(--fg-dim);
  }
  .pill-badge.ok {
    color: var(--ok);
    border-color: var(--ok);
  }
  .pill-badge.warn {
    color: var(--warn);
    border-color: var(--warn);
  }
  .pill-tag {
    display: inline-block;
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--panel-elev);
    border: 1px solid var(--border);
    color: var(--accent);
    font-size: 11.5px;
    margin: 1px 3px 1px 0;
  }
  .f {
    margin-right: 10px;
  }
  .k {
    color: var(--fg-dim);
  }

  /* Trends Grid */
  .dash-trends-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
    gap: 12px;
  }
  .dash-trend {
    margin: 0;
    padding: 10px 12px;
    background: var(--panel-elev);
    border: 1px solid var(--border);
    border-radius: 8px;
    color: var(--accent);
  }
  .dash-trend.featured {
    grid-column: 1 / -1;
  }
  .trend-cap {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    margin-bottom: 6px;
    color: var(--fg);
    font-size: 12.5px;
    font-weight: 600;
    text-transform: capitalize;
  }
  .trend-val {
    font-variant-numeric: tabular-nums;
    color: var(--accent);
  }
  .trend-svg {
    display: block;
    width: 100%;
    height: 68px;
  }
  .dash-trend.featured .trend-svg {
    height: 118px;
  }
  .trend-grid {
    stroke: var(--border);
    stroke-width: 0.6;
  }

  /* Tables (Tokens & Usage) */
  .dash-tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: 12.5px;
  }
  .dash-tbl caption {
    text-align: left;
    color: var(--fg-dim);
    font-size: 12px;
    margin-bottom: 6px;
  }
  .dash-tbl th,
  .dash-tbl td {
    text-align: left;
    padding: 6px 8px;
    border-bottom: 1px solid var(--border);
    vertical-align: top;
  }
  .dash-tbl th {
    color: var(--fg-dim);
    font-weight: 500;
    font-size: 12px;
  }
  .dash-tbl th.num,
  .dash-tbl td.num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .dash-tbl tbody tr:hover td {
    background: var(--row-hover);
  }
  .dash-tbl tr.flagged td {
    background: var(--panel-elev);
  }
  .warn-txt {
    color: var(--warn);
  }
  .usage-block + .usage-block {
    margin-top: 12px;
    padding-top: 10px;
    border-top: 1px solid var(--border);
  }
  .usage-empty {
    padding: 6px 10px;
    border-radius: 6px;
    background: var(--panel-elev);
    border: 1px solid var(--border);
  }

  /* All Sections Cache Grid */
  .dash-sections {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(230px, 1fr));
    gap: 10px;
  }
  .dash-section {
    border: 1px solid var(--border);
    border-radius: 8px;
    padding: 10px 12px;
    background: var(--bg-side);
  }
  .dash-title {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 6px;
  }
  .dash-badge {
    font-size: 11px;
    padding: 1px 6px;
    border: 1px solid var(--border);
    border-radius: 4px;
    color: var(--fg-dim);
  }
  .badge-fresh .dash-badge {
    color: var(--ok);
    border-color: var(--ok);
  }
  .badge-kept,
  .badge-error {
    border-color: var(--warn);
  }
  .badge-kept .dash-badge,
  .badge-error .dash-badge {
    color: var(--warn);
    border-color: var(--warn);
  }
  .badge-unread,
  .badge-unavailable {
    opacity: 0.75;
    border-style: dashed;
  }
  .dash-age {
    font-size: 12px;
    color: var(--fg-dim);
    margin-top: 2px;
  }
  .dash-facts {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 2px 10px;
    margin: 6px 0 0;
    font-size: 12px;
  }
  .dash-facts dt {
    color: var(--fg-dim);
  }
  .dash-facts dd {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .line.draw {
    stroke-dasharray: 600;
    stroke-dashoffset: 600;
    animation: dash-draw 600ms ease-out forwards;
  }
  @keyframes dash-draw {
    to {
      stroke-dashoffset: 0;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .line.draw {
      animation: none;
      stroke-dashoffset: 0;
    }
  }
</style>
