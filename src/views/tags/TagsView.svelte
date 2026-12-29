<script lang="ts">
  // NAV-08: vault tag tree with counts; selecting tags lists notes having all of them. Text only.
  import { onDestroy } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import { useVersion } from "../../model/bridge.svelte";
  import type { SidebarPanelProps } from "../sidebar/registry";
  import { buildTagTree, filesForTags, type TagNode } from "./tags-model";

  let { services }: SidebarPanelProps = $props();
  // svelte-ignore state_referenced_locally
  const { metadataCache, workspace, vault } = services;
  const cacheVersion = useVersion(metadataCache, ["resolved", "changed", "deleted"]);
  onDestroy(() => cacheVersion.dispose());

  const selected = new SvelteSet<string>(); // lowercase tag keys
  const collapsed = new SvelteSet<string>();

  const model = $derived.by(() => {
    void cacheVersion.current;
    if (!metadataCache.isReady) return { kind: "indexing" as const };
    const tree = buildTagTree(metadataCache.getTags());
    const sel = [...selected];
    return { kind: "ready" as const, tree, results: sel.length ? filesForTags(metadataCache, sel) : null };
  });

  const baseName = (p: string): string => p.slice(p.lastIndexOf("/") + 1).replace(/\.md$/i, "");

  function toggleSel(tag: string) {
    const k = tag.toLowerCase();
    if (selected.has(k)) selected.delete(k);
    else selected.add(k);
  }
  function toggleOpen(tag: string) {
    const k = tag.toLowerCase();
    if (collapsed.has(k)) collapsed.delete(k);
    else collapsed.add(k);
  }
  function open(path: string, e: MouseEvent) {
    const file = vault.getFileByPath(path);
    if (file) void workspace.openFile(file, { newLeaf: e.metaKey || e.ctrlKey });
  }
</script>

{#snippet row(n: TagNode, depth: number)}
  <li>
    <div class="lattice-tag-row" style:padding-left="{depth * 14 + 8}px" data-testid="tag-row">
      {#if n.children.length}
        <button
          type="button"
          class="twisty"
          aria-expanded={!collapsed.has(n.tag.toLowerCase())}
          aria-label="Toggle {n.name}"
          onclick={() => toggleOpen(n.tag)}>{collapsed.has(n.tag.toLowerCase()) ? "▸" : "▾"}</button
        >
      {:else}
        <span class="twisty"></span>
      {/if}
      <button
        type="button"
        class="name"
        aria-pressed={selected.has(n.tag.toLowerCase())}
        title={n.tag}
        onclick={() => toggleSel(n.tag)}>{n.name}</button
      >
      <span class="count">{n.total}</span>
    </div>
    {#if n.children.length && !collapsed.has(n.tag.toLowerCase())}
      <ul class="lattice-links-list">
        {#each n.children as c (c.tag)}
          {@render row(c, depth + 1)}
        {/each}
      </ul>
    {/if}
  </li>
{/snippet}

<div class="lattice-links-panel" data-testid="tags-panel">
  {#if model.kind === "indexing"}
    <p class="lattice-links-empty">Indexing...</p>
  {:else if model.tree.length === 0}
    <p class="lattice-links-empty">No tags found</p>
  {:else}
    <ul class="lattice-links-list">
      {#each model.tree as n (n.tag)}
        {@render row(n, 0)}
      {/each}
    </ul>
    {#if model.results}
      <div class="lattice-tags-results" data-testid="tags-results">
        <button type="button" class="lattice-tags-clear" onclick={() => selected.clear()}>Clear</button>
        {#if model.results.length === 0}
          <p class="lattice-links-empty">No matching notes</p>
        {:else}
          <ul class="lattice-links-list">
            {#each model.results as p (p)}
              <li class="lattice-tag-row">
                <button type="button" class="name" title={p} onclick={(e) => open(p, e)}>{baseName(p)}</button>
              </li>
            {/each}
          </ul>
        {/if}
      </div>
    {/if}
  {/if}
</div>
