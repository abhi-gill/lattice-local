<script lang="ts">
  // Pages tab: paged list of a brain's pages, open one to read its body as text. Titles and bodies are untrusted:
  // text nodes only (D-15). The brain is captured when the tab is created or refreshed, so a later switch of the
  // active brain cannot retarget a request that is already in flight or a "load more" for this list.
  import { onDestroy } from "svelte";
  import { getBrainPage, listBrainPages } from "../../ipc/brain";
  import type { BrainPage, PageRef } from "../../ipc/brain-types";
  import type { BrainStore, BrainTarget } from "./brain-store";
  import { appendPage, readErrorMessage, sanitizeForDisplay } from "./pages-model";

  let { store }: { store: BrainStore } = $props();

  // svelte-ignore state_referenced_locally
  let target = $state.raw<BrainTarget | null>(store.captureTarget());
  let items = $state<PageRef[]>([]);
  let cursor = $state<string | null>(null);
  let listStale = $state(false);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let page = $state<BrainPage | null>(null);
  let pageError = $state<string | null>(null);
  let opening = $state<string | null>(null);
  let loaded = $state(false);
  let generation = 0;
  let alive = true;
  onDestroy(() => (alive = false));

  async function loadFirst() {
    const gen = ++generation;
    target = store.captureTarget();
    items = [];
    cursor = null;
    listStale = false;
    page = null;
    pageError = null;
    error = null;
    if (!target) return;
    await fetchPage(gen, target, null);
  }

  async function fetchPage(gen: number, t: BrainTarget, at: string | null) {
    loading = true;
    try {
      const res = await listBrainPages(t.brainId, at);
      if (!alive || gen !== generation) return;
      items = appendPage(at === null ? [] : items, res);
      cursor = res.nextCursor;
      listStale = res.stale;
      error = null;
    } catch (e) {
      if (!alive || gen !== generation) return;
      error = readErrorMessage(e, "pages");
    } finally {
      if (alive && gen === generation) {
        loading = false;
        loaded = true;
      }
    }
  }

  function loadMore() {
    if (!target || !cursor || loading) return;
    void fetchPage(generation, target, cursor);
  }

  async function open(ref: PageRef) {
    if (!target) return;
    const gen = generation;
    const t = target;
    opening = ref.id;
    pageError = null;
    try {
      const res = await getBrainPage(t.brainId, ref.id);
      if (!alive || gen !== generation) return;
      page = res;
    } catch (e) {
      if (!alive || gen !== generation) return;
      pageError = readErrorMessage(e, "page");
    } finally {
      if (alive && gen === generation) opening = null;
    }
  }

  void loadFirst();
</script>

<div class="lattice-brain-pages" data-testid="brain-pages-tab">
  {#if target}<p class="lattice-brain-note" data-testid="brain-pages-brain">Pages in: {target.brainName}</p>{/if}
  {#if page}
    <div data-testid="brain-page-reader">
      <button type="button" data-testid="brain-page-back" onclick={() => (page = null)}>Back</button>
      <h4 data-testid="brain-page-title">{sanitizeForDisplay(page.title)}</h4>
      {#if page.stale}<span class="lattice-brain-flag" data-testid="brain-page-stale">stale (offline copy)</span>{/if}
      {#if page.truncated}<span class="lattice-brain-flag" data-testid="brain-page-truncated">truncated</span>{/if}
      <pre class="lattice-brain-body" data-testid="brain-page-body">{sanitizeForDisplay(page.body)}</pre>
    </div>
  {:else}
    <div>
      <button type="button" data-testid="brain-pages-refresh" disabled={loading} onclick={() => void loadFirst()}>Refresh</button>
      {#if listStale}<span class="lattice-brain-flag" data-testid="brain-pages-stale">stale (offline copy)</span>{/if}
    </div>
    {#if error}<p class="lattice-brain-note" role="alert" data-testid="brain-pages-error">{error}</p>{/if}
    {#if pageError}<p class="lattice-brain-note" role="alert" data-testid="brain-page-error">{pageError}</p>{/if}
    {#if items.length > 0}
      <ul class="lattice-links-list" data-testid="brain-pages-list">
        {#each items as p (p.id)}
          <li data-testid="brain-pages-item">
            <button type="button" class="lattice-brain-page-btn" disabled={opening === p.id} onclick={() => void open(p)}>{sanitizeForDisplay(p.title) || sanitizeForDisplay(p.id)}</button>
          </li>
        {/each}
      </ul>
      {#if cursor}
        <button type="button" data-testid="brain-pages-more" disabled={loading} onclick={loadMore}>Load more</button>
      {/if}
    {:else if loaded && !loading && !error}
      <p class="lattice-links-empty" data-testid="brain-pages-empty">No pages</p>
    {/if}
  {/if}
</div>

<style>
  .lattice-brain-pages {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .lattice-brain-note {
    margin: 0;
    font-size: 0.8em;
    opacity: 0.75;
    overflow-wrap: anywhere;
  }
  .lattice-brain-flag {
    font-size: 0.75em;
    border: 1px solid currentColor;
    border-radius: 3px;
    padding: 0 4px;
    opacity: 0.8;
  }
  .lattice-brain-body {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font-size: 0.85em;
    margin: 0;
  }
  .lattice-brain-page-btn {
    background: none;
    border: none;
    padding: 0;
    text-align: left;
    cursor: pointer;
    color: inherit;
    overflow-wrap: anywhere;
  }
  h4 {
    margin: 4px 0;
    font-size: 0.9em;
    overflow-wrap: anywhere;
  }
</style>
