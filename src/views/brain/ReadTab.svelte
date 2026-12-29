<script lang="ts">
  // Shared body of the Search and Recall tabs: submit -> explicit brain ids captured NOW -> streamed, merged,
  // attributed results. Brain names and result text are untrusted: text nodes only (D-15).
  import { onDestroy } from "svelte";
  import type { BrainRunStatus } from "./search-session";
  import { createSearchSession, defaultDeps } from "./search-session";
  import type { BrainStore } from "./brain-store";
  import ResultList from "./ResultList.svelte";

  let { kind, store }: { kind: "search" | "recall"; store: BrainStore } = $props();
  // svelte-ignore state_referenced_locally
  const session = createSearchSession(kind, defaultDeps(kind, (id) => store.brains.find((b) => b.id === id)?.name ?? id));

  // svelte-ignore state_referenced_locally
  const label = kind === "search" ? "Search brains" : "Recall facts";
  // svelte-ignore state_referenced_locally
  const slotName = kind === "search" ? "search" : "recall";

  let rev = $state(0);
  let query = $state("");
  let submitted = $state(false);
  /** Frozen at submit; later active-brain or scope changes never rewrite it. */
  let searchingIn = $state("");
  let nothingToQuery = $state(false);
  const unsub = session.subscribe(() => rev++);
  onDestroy(() => {
    unsub();
    session.dispose();
  });

  const view = $derived.by(() => {
    void rev;
    const s = session.state;
    return { running: s.running, rows: s.rows, error: s.error, chips: [...s.perBrain].map(([id, p]) => ({ id, ...p })) };
  });

  const STATUS: Record<BrainRunStatus, string> = {
    pending: "searching",
    ok: "ok",
    stale: "offline, cached results",
    degraded: "degraded",
    error: "error",
    cancelled: "cancelled",
  };

  /** Drop brains that are disabled or whose capability profile is known and has no usable slot for this tab. */
  function eligible(ids: string[]): string[] {
    return ids.filter((id) => {
      const b = store.brains.find((x) => x.id === id);
      if (!b || !b.enabled) return false;
      const profile = store.caps[id];
      if (!profile) return true; // unknown yet: Rust reports a per-brain slot error if it truly cannot serve it
      return profile.slots.some((s) => s.slot === slotName && s.source !== "none");
    });
  }

  function submit(e?: Event) {
    e?.preventDefault();
    const q = query.trim();
    if (!q) return;
    const ids = eligible(store.captureScope());
    submitted = true;
    nothingToQuery = ids.length === 0;
    searchingIn = ids.map((id) => store.brains.find((b) => b.id === id)?.name ?? id).join(", ");
    if (ids.length === 0) {
      session.cancel();
      return;
    }
    void session.run(q, ids, 20);
  }
</script>

<div class="lattice-brain-read" data-testid="brain-{kind}-tab">
  <form onsubmit={submit} class="lattice-brain-read-form">
    <input type="text" aria-label={label} placeholder={label} bind:value={query} data-testid="brain-{kind}-input" />
    <button type="submit" data-testid="brain-{kind}-submit">{kind === "search" ? "Search" : "Recall"}</button>
    {#if view.running}<button type="button" data-testid="brain-{kind}-cancel" onclick={() => session.cancel()}>Cancel</button>{/if}
  </form>

  {#if submitted}
    {#if nothingToQuery}
      <p class="lattice-links-empty" data-testid="brain-{kind}-none">No selected brain exposes {slotName}</p>
    {:else}
      <p class="lattice-brain-note" data-testid="brain-searching-in">Searching in: {searchingIn}</p>
    {/if}
  {/if}

  {#if view.error}<p class="lattice-brain-note" role="alert" data-testid="brain-{kind}-error">{view.error}</p>{/if}

  {#if view.chips.length > 0}
    <ul class="lattice-links-list lattice-brain-chips" data-testid="brain-run-chips" aria-live="polite">
      {#each view.chips as c (c.id)}
        <li data-testid="brain-run-chip" data-status={c.status}>{c.name}: {STATUS[c.status]}{c.error ? ` (${c.error})` : ""}</li>
      {/each}
    </ul>
  {/if}

  {#if view.rows.length > 0}
    <ResultList rows={view.rows} />
  {:else if submitted && !nothingToQuery && !view.running && !view.error}
    <p class="lattice-links-empty" data-testid="brain-{kind}-empty">No results</p>
  {/if}
</div>

<style>
  .lattice-brain-read {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .lattice-brain-read-form {
    display: flex;
    gap: 4px;
  }
  .lattice-brain-read-form input {
    flex: 1;
    min-width: 0;
  }
  .lattice-brain-note {
    margin: 0;
    font-size: 0.8em;
    opacity: 0.75;
    overflow-wrap: anywhere;
  }
  .lattice-brain-chips {
    font-size: 0.8em;
  }
</style>
