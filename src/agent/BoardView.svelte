<script lang="ts">
  // PM Board (AGNT-01): read-only kanban of PM projects. Text interpolation only; no mutating controls.
  import type { AgentTabProps } from "./tabs";
  import type { BoardModel } from "./pm/pm-model";

  let { store, openPath }: AgentTabProps = $props();
  const entry = $derived(store.get<BoardModel>("board"));
  const model = $derived(entry?.data);
  const problems = $derived(model ? model.errorRows.length + model.warnings.length : 0);
</script>

<div class="lattice-board" data-testid="board-view">
  <div class="lattice-board-bar">
    {#if !entry || (entry.status === "loading" && !model)}
      <span data-testid="board-status">Loading...</span>
    {:else if entry.updating}
      <span data-testid="board-status">Updating...</span>
    {/if}
    <button type="button" data-testid="board-refresh" onclick={() => void store.refresh("board")}>Refresh</button>
  </div>
  {#if entry?.status === "error" && !model}
    <p class="lattice-board-empty">{entry.error ?? "could not read agent files"}</p>
  {/if}
  {#if model}
    {#if model.projects.length === 0}
      <p class="lattice-board-empty">No PM boards found. The agent creates them with plan_to_tickets.</p>
    {/if}
    {#each model.projects as project (project.path)}
      <section class="lattice-board-project" data-testid="board-project">
        <h3>{project.title}</h3>
        <p class="lattice-board-progress">{project.progress.done} / {project.progress.total} done</p>
        {#if project.tickets.length === 0}
          <p class="lattice-board-empty">No tickets yet</p>
        {:else}
          <div class="lattice-board-columns">
            {#each project.columns as col (col.status)}
              <div class="lattice-board-col" role="group" aria-label={col.label} data-testid="board-col-{col.status}">
                <h4>{col.label} ({col.tickets.length})</h4>
                <ul>
                  {#each col.tickets as t (t.path)}
                    <li>
                      <button
                        type="button"
                        class="lattice-board-ticket"
                        class:milestone={t.type === "milestone"}
                        data-testid="ticket-{t.id}"
                        data-status={t.status}
                        onclick={() => openPath(t.path)}
                      >
                        <span class="tid">{t.id}</span>
                        <span class="ttitle">{t.title}</span>
                        {#if t.type === "milestone"}<span class="badge" aria-label="milestone">milestone</span>{/if}
                        {#if t.blocked}<span class="badge" aria-label="blocked by dependency">blocked</span>{/if}
                        {#if t.gated}<span class="badge" aria-label="gated">gated</span>{/if}
                        {#if t.delegated}<span class="badge" aria-label="delegated">delegated</span>{/if}
                        {#if t.overdue}<span class="badge" aria-label="overdue">overdue</span>{/if}
                        {#if t.duplicate}<span class="badge" aria-label="duplicate id">duplicate id</span>{/if}
                        {#if t.unknownDeps.length}<span class="badge" aria-label="unknown dependency">unknown dependency</span>{/if}
                        {#if t.gated}<span class="detail" data-testid="gate-{t.id}">{t.gate}</span>{/if}
                        {#if t.delegated && t.logTail}<span class="detail" data-testid="log-{t.id}">{t.logTail}</span>{/if}
                      </button>
                    </li>
                  {/each}
                </ul>
              </div>
            {/each}
          </div>
        {/if}
      </section>
    {/each}
    {#if problems > 0}
      <details class="lattice-board-problems" data-testid="board-problems">
        <summary>Problems ({problems})</summary>
        <ul>
          {#each model.errorRows as e (e.path + e.message)}
            <li><span>{e.path}</span>: <span>{e.message}</span></li>
          {/each}
          {#each model.warnings as w (w)}
            <li>{w}</li>
          {/each}
        </ul>
      </details>
    {/if}
  {/if}
</div>

<style>
  .lattice-board {
    padding: 6px 8px;
  }
  .lattice-board-bar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
  }
  .lattice-board-empty {
    opacity: 0.7;
  }
  .lattice-board-columns {
    display: flex;
    gap: 8px;
    overflow-x: auto;
    align-items: flex-start;
  }
  .lattice-board-col {
    min-width: 180px;
    flex: 0 0 180px;
  }
  .lattice-board-col ul,
  .lattice-board-problems ul {
    list-style: none;
    padding: 0;
    margin: 0;
  }
  .lattice-board-ticket {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    width: 100%;
    text-align: left;
    margin-bottom: 4px;
    padding: 4px 6px;
    border: 1px solid var(--background-modifier-border, #8883);
    border-radius: 4px;
    background: none;
    color: inherit;
    cursor: pointer;
    overflow-wrap: anywhere;
  }
  .lattice-board-ticket.milestone {
    border-style: dashed;
    font-weight: 600;
  }
  .tid {
    opacity: 0.7;
  }
  .badge {
    font-size: 0.75em;
    padding: 0 4px;
    border: 1px solid currentColor;
    border-radius: 3px;
  }
  .detail {
    flex-basis: 100%;
    font-size: 0.8em;
    opacity: 0.8;
    overflow-wrap: anywhere;
  }
</style>
