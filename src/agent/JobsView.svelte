<script lang="ts">
  // Jobs (AGNT-02): read-only jobs status, runs timeline, reviews, definitions. Text interpolation only;
  // the only action is "Open definition" (no run/trigger). Scope and definition bodies are never in the model.
  import type { AgentTabProps } from "./tabs";
  import type { JobsDashboard } from "./jobs/jobs-source";

  let { store, openPath }: AgentTabProps = $props();
  const entry = $derived(store.get<JobsDashboard>("jobs"));
  const model = $derived(entry?.data);
  const pendingTotal = $derived(model ? model.reviews.reduce((n, r) => n + r.pending, 0) : 0);

  const fmt = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
  function when(raw: string | null): string {
    if (raw === null) return "";
    const t = Date.parse(raw);
    return Number.isNaN(t) ? raw : fmt.format(new Date(t));
  }
  const stateLabel: Record<string, string> = { never: "never run", ok: "ok", overdue: "overdue", attention: "needs attention" };
  const dateOf = (p: string) => /(\d{4}-\d{2}-\d{2}(?:-\d+)?)\.md$/.exec(p)?.[1] ?? p;
</script>

<div class="lattice-jobs" data-testid="jobs-view">
  <div class="lattice-jobs-bar">
    {#if !entry || (entry.status === "loading" && !model)}
      <span data-testid="jobs-status">Loading...</span>
    {:else if entry.updating}
      <span data-testid="jobs-status">Updating...</span>
    {/if}
    <button type="button" data-testid="jobs-refresh" onclick={() => void store.refresh("jobs")}>Refresh</button>
  </div>
  {#if entry?.status === "error" && !model}
    <p class="lattice-jobs-empty">{entry.error ?? "could not read agent files"}</p>
  {/if}
  {#if model}
    {#each model.errors as e (e.section)}
      <p class="lattice-jobs-empty" data-testid="jobs-error-{e.section}">Could not read {e.section}</p>
    {/each}

    <section data-testid="jobs-list">
      <h3>Jobs</h3>
      {#if model.jobs.length === 0}
        <p class="lattice-jobs-empty">No jobs defined</p>
      {:else}
        <ul>
          {#each model.jobs as j (j.name)}
            <li class="job state-{j.state}" data-testid="job-{j.name}" data-state={j.state}>
              <span class="jname">{j.name}</span>
              {#if j.kind}<span class="badge">{j.kind}</span>{/if}
              {#if j.schedule}<span class="badge">{j.schedule}</span>{/if}
              {#if j.state === "never"}
                <span class="detail">never run</span>
              {:else}
                <span class="detail" title={j.lastRun ?? ""}>{when(j.lastRun)}</span>
                <span class="detail outcome">{stateLabel[j.state] ?? j.state}{j.lastStatus ? `: ${j.lastStatus}` : ""}</span>
              {/if}
              {#if j.lastResult}<span class="detail">{j.lastResult}</span>{/if}
            </li>
          {/each}
        </ul>
      {/if}
    </section>

    <section data-testid="jobs-runs">
      <h3>Runs</h3>
      {#if model.runs.length === 0}
        <p class="lattice-jobs-empty">{model.runsMessage ?? "No runs recorded"}</p>
      {/if}
      {#each model.runs as d (d.day)}
        <h4 data-testid="run-day">{d.day}</h4>
        <ul>
          {#each d.runs as r, i (r.at + i)}
            <li data-testid="run-row">
              <span class="jname">{r.job}</span>
              {#if r.source}<span class="badge" data-testid="run-source">{r.source}</span>{/if}
              <span class="detail" title={r.at}>{when(r.at)}</span>
              {#if r.status}<span class="detail">{r.status}</span>{/if}
              {#if r.summary}<span class="detail">{r.summary}</span>{/if}
              {#if r.link}
                {#if r.link.linkable}
                  <button type="button" class="link" data-testid="run-link" onclick={() => openPath(r.link!.value)}>{r.link.value}</button>
                {:else}
                  <span class="detail" data-testid="run-link-text">{r.link.value}</span>
                {/if}
              {/if}
              {#each r.paths as p, k (p.change + p.path + k)}
                <span class="detail">
                  {p.change}
                  {#if p.from}<span>{p.from} -&gt; </span>{/if}
                  {#if p.linkable}
                    <button type="button" class="link" data-testid="run-path" onclick={() => openPath(p.path)}>{p.path}</button>
                  {:else}
                    <span data-testid="run-path-text">{p.path}</span>
                  {/if}
                </span>
              {/each}
            </li>
          {/each}
        </ul>
      {/each}
    </section>

    <section data-testid="jobs-reviews">
      <h3>
        Reviews
        {#if pendingTotal > 0}<span class="badge" data-testid="reviews-pending-total">{pendingTotal} awaiting decision</span>{/if}
      </h3>
      {#if model.reviews.length === 0}
        <p class="lattice-jobs-empty">No reviews</p>
      {:else}
        <ul>
          {#each model.reviews as r (r.path)}
            <li>
              <button type="button" class="link" data-testid="review-{dateOf(r.path)}" onclick={() => openPath(r.path)}>
                <span>{r.date ?? r.path}</span>
                {#if r.status}<span class="badge">{r.status}</span>{/if}
                {#if r.sourcesReached}<span class="detail">sources: {r.sourcesReached}</span>{/if}
                {#if r.pending > 0}<span class="badge" data-testid="review-pending">{r.pending} awaiting decision</span>{/if}
                {#if r.error}<span class="detail">could not fully read</span>{/if}
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </section>

    <section data-testid="jobs-defs">
      <h3>Definitions</h3>
      {#if model.definitions.length === 0}
        <p class="lattice-jobs-empty">No definitions</p>
      {:else}
        <ul>
          {#each model.definitions as d (d.path)}
            <li data-testid="def-{d.name}">
              <span class="jname">{d.name}</span>
              {#if d.definitionError}<span class="detail">could not read definition</span>{/if}
              {#if d.kind}<span class="badge">{d.kind}</span>{/if}
              {#if d.schedule}<span class="badge">{d.schedule}</span>{/if}
              {#if d.status}<span class="badge">{d.status}</span>{/if}
              <button type="button" onclick={() => openPath(d.path)}>Open definition</button>
            </li>
          {/each}
        </ul>
      {/if}
    </section>

    {#if model.diagnostics.length > 0}
      <details class="lattice-jobs-problems" data-testid="jobs-problems">
        <summary>Problems ({model.diagnostics.length})</summary>
        <ul>
          {#each model.diagnostics as d (d)}
            <li>{d}</li>
          {/each}
        </ul>
      </details>
    {/if}
  {/if}
</div>

<style>
  .lattice-jobs {
    padding: 6px 8px;
  }
  .lattice-jobs-bar {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  .lattice-jobs-empty {
    opacity: 0.7;
  }
  .lattice-jobs ul {
    list-style: none;
    padding: 0;
    margin: 0;
  }
  .lattice-jobs li {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin-bottom: 4px;
    overflow-wrap: anywhere;
  }
  .state-never {
    opacity: 0.75;
  }
  .state-overdue .outcome,
  .state-attention .outcome {
    font-weight: 600;
  }
  .jname {
    font-weight: 600;
  }
  .badge {
    font-size: 0.75em;
    padding: 0 4px;
    border: 1px solid currentColor;
    border-radius: 3px;
  }
  .detail {
    font-size: 0.85em;
    opacity: 0.85;
  }
  .link {
    background: none;
    border: none;
    padding: 0;
    color: inherit;
    text-align: left;
    text-decoration: underline;
    cursor: pointer;
    overflow-wrap: anywhere;
  }
</style>
