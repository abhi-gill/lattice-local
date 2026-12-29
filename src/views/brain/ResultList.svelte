<script lang="ts">
  // Merged, attributed result rows. Everything here is untrusted brain output: text nodes only (D-15), no raw HTML
  // injection, and no anchors, so a remote uri is shown as inert text and is never followed.
  import type { MergedRow } from "./merge";

  let { rows }: { rows: MergedRow[] } = $props();
  let openKey = $state<string | null>(null);

  const alsoIn = (row: MergedRow): string[] => {
    const out: string[] = [];
    for (const o of row.origins) if (o.brainName !== row.primary.brainName && !out.includes(o.brainName)) out.push(o.brainName);
    return out;
  };
  const toggle = (key: string) => (openKey = openKey === key ? null : key);
</script>

<ul class="lattice-links-list lattice-brain-results" data-testid="brain-results">
  {#each rows as row (row.key)}
    {@const others = alsoIn(row)}
    <li data-testid="brain-result" data-expanded={openKey === row.key}>
      <button type="button" class="lattice-brain-result-btn" aria-expanded={openKey === row.key} onclick={() => toggle(row.key)}>
        <span class="lattice-brain-result-title" data-testid="brain-result-title">{row.primary.title}</span>
        <span class="lattice-brain-badge" data-testid="brain-badge">{row.primary.brainName}</span>
        {#if row.stale}<span class="lattice-brain-flag" data-testid="brain-stale">stale</span>{/if}
        {#if row.degraded}<span class="lattice-brain-flag" data-testid="brain-degraded">degraded</span>{/if}
      </button>
      <div class="lattice-brain-result-snippet" data-testid="brain-result-snippet">{row.primary.snippet}</div>
      {#if others.length > 0}
        <div class="lattice-brain-also" data-testid="brain-also">also in {others.join(", ")}</div>
      {/if}
      {#if openKey === row.key}
        <div class="lattice-brain-detail" data-testid="brain-result-detail">
          {#if row.primary.uri}<div data-testid="brain-result-uri">{row.primary.uri}</div>{/if}
          <ul class="lattice-links-list">
            {#each row.origins as o (o.brainId + "\u0000" + o.id)}
              <li>{o.brainName}: rank {o.rank}</li>
            {/each}
          </ul>
        </div>
      {/if}
    </li>
  {/each}
</ul>

<style>
  .lattice-brain-results li {
    padding: 4px 0;
    overflow-wrap: anywhere;
  }
  .lattice-brain-result-btn {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    align-items: baseline;
    width: 100%;
    text-align: left;
    background: none;
    border: none;
    padding: 0;
    cursor: pointer;
    color: inherit;
  }
  .lattice-brain-result-title {
    font-weight: 600;
  }
  .lattice-brain-badge,
  .lattice-brain-flag {
    font-size: 0.75em;
    border: 1px solid currentColor;
    border-radius: 3px;
    padding: 0 4px;
    opacity: 0.8;
  }
  .lattice-brain-result-snippet,
  .lattice-brain-also,
  .lattice-brain-detail {
    font-size: 0.85em;
    opacity: 0.85;
  }
</style>
