<script lang="ts">
  // Offline write queue of the ACTIVE brain. The brain id used for retry/discard is the id the list was loaded for,
  // fixed in each row's data; the active brain is never re-read at click time. Previews and names are text only.
  import { onDestroy, onMount } from "svelte";
  import { discardBrainQueueItem, listBrainQueue, onBrainQueueChanged, retryBrainQueueItem } from "../../ipc/brain";
  import type { QueueItem } from "../../ipc/brain-types";
  import { describeError } from "./settings/connectors-model";
  import type { BrainStore } from "./brain-store";
  import { canDiscard, canRetry, pendingCount, sortQueue, stateHelp, stateLabel } from "./queue-model";

  let { store, oncount }: { store: BrainStore; oncount?: (n: number) => void } = $props();

  let items = $state.raw<QueueItem[]>(emptyList());
  /** Brain the current list belongs to. */
  let loadedFor = $state<string | null>(null);
  let confirming = $state<number | null>(null);
  let error = $state<string | null>(null);
  let seq = 0;
  let disposed = false;
  let unlisten: (() => void) | null = null;

  function emptyList(): QueueItem[] {
    return Array.from<QueueItem>({ length: 0 });
  }

  async function refresh(brainId: string | null): Promise<void> {
    const mine = ++seq;
    if (!brainId) {
      items = emptyList();
      loadedFor = null;
      oncount?.(0);
      return;
    }
    try {
      const list = sortQueue(await listBrainQueue(brainId));
      if (disposed || mine !== seq) return;
      items = list;
      loadedFor = brainId;
      confirming = null;
      error = null;
      oncount?.(pendingCount(list));
    } catch (e) {
      if (disposed || mine !== seq) return;
      error = describeError(e);
    }
  }

  // svelte-ignore state_referenced_locally
  const unsub = store.subscribe(() => {
    if (store.activeId !== loadedFor) void refresh(store.activeId);
  });

  onMount(() => {
    void refresh(store.activeId);
    void onBrainQueueChanged((p) => {
      if (p.brainId === loadedFor) void refresh(loadedFor);
    }).then((u) => {
      if (disposed) u();
      else unlisten = u;
    });
  });
  onDestroy(() => {
    disposed = true;
    unsub();
    unlisten?.();
  });

  async function retry(item: QueueItem) {
    error = null;
    try {
      await retryBrainQueueItem(item.brainId, item.id);
    } catch (e) {
      error = describeError(e);
    }
    await refresh(loadedFor);
  }

  async function discard(item: QueueItem) {
    confirming = null;
    error = null;
    try {
      await discardBrainQueueItem(item.brainId, item.id);
    } catch (e) {
      error = describeError(e);
    }
    await refresh(loadedFor);
  }
</script>

<div data-testid="brain-queue-tab">
  {#if items.length === 0}
    <p class="lattice-links-empty" data-testid="brain-queue-empty">Nothing queued</p>
  {:else}
    <ul class="lattice-links-list" data-testid="brain-queue-list">
      {#each items as item (item.id)}
        {@const help = stateHelp(item)}
        <li data-testid="brain-queue-item" data-state={item.state}>
          <span class="lattice-brain-flag" data-testid="brain-queue-state">{stateLabel(item.state)}</span>
          <span data-testid="brain-queue-preview">{item.preview}</span>
          {#if help}<div class="lattice-brain-also" data-testid="brain-queue-help">{help}</div>{/if}
          {#if confirming === item.id}
            <div role="alertdialog" aria-label="Confirm discard" data-testid="brain-queue-confirm">
              <span>Discard this note?</span>
              <button type="button" data-testid="brain-queue-discard-yes" onclick={() => void discard(item)}>Discard</button>
              <button type="button" data-testid="brain-queue-discard-no" onclick={() => (confirming = null)}>Keep</button>
            </div>
          {:else}
            <span class="lattice-queue-row">
              {#if canRetry(item)}<button type="button" data-testid="brain-queue-retry" onclick={() => void retry(item)}>Retry</button>{/if}
              {#if canDiscard(item)}<button type="button" data-testid="brain-queue-discard" onclick={() => (confirming = item.id)}>Discard</button>{/if}
            </span>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
  {#if error}<p role="alert" data-testid="brain-queue-error">{error}</p>{/if}
</div>

<style>
  li {
    padding: 4px 0;
    overflow-wrap: anywhere;
  }
  .lattice-brain-flag {
    font-size: 0.75em;
    border: 1px solid currentColor;
    border-radius: 3px;
    padding: 0 4px;
    margin-right: 4px;
  }
  .lattice-brain-also {
    font-size: 0.85em;
    opacity: 0.85;
  }
  .lattice-queue-row {
    display: flex;
    gap: 4px;
  }
</style>
