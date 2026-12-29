<script lang="ts">
  // SYNC-02: lossless conflict copies. Lists the `*.conflict`-style conflict-copy files from
  // sync_conflicts_list (D-14: "Note (conflict <device> <ISO>).md", never a silent overwrite) and lets
  // the user open each one in the editor. A sync:conflict event adds a row live (via the store). Paths and
  // device names are untrusted → text only (L-09).
  import { onDestroy, onMount } from "svelte";
  import { getSyncStore } from "./sync-store";

  let { onopen }: { onopen?: (path: string) => void } = $props();

  const store = getSyncStore();
  let rev = $state(0);
  const unsub = store.subscribe(() => rev++);
  onMount(() => void store.load());
  onDestroy(unsub);

  const conflicts = $derived.by(() => {
    void rev;
    return store.conflicts;
  });
</script>

<section class="lattice-conflicts" data-testid="conflict-list">
  <h3>Conflicts</h3>
  {#if conflicts.length === 0}
    <p data-testid="conflict-empty">No conflicts. Concurrent edits are preserved as separate conflict copies, never overwritten.</p>
  {:else}
    <ul>
      {#each conflicts as c (c.file_id)}
        <li data-testid="conflict-item">
          <button type="button" data-testid="conflict-open" onclick={() => onopen?.(c.path)}>
            <span data-testid="conflict-path">{c.path}</span>
          </button>
          <span class="meta" data-testid="conflict-meta">from {c.device} · {c.detected_at}</span>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .lattice-conflicts ul {
    list-style: none;
    padding: 0;
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .lattice-conflicts li {
    display: flex;
    flex-direction: column;
    gap: 2px;
    overflow-wrap: anywhere;
  }
  .lattice-conflicts button {
    text-align: left;
    background: none;
    border: none;
    padding: 0;
    cursor: pointer;
    color: var(--link-color, #3a7fd6);
    font: inherit;
    text-decoration: underline;
  }
  .meta {
    color: var(--text-muted, #888);
    font-size: 0.85em;
  }
  h3 {
    margin: 0 0 6px;
    font-size: 1em;
  }
</style>
