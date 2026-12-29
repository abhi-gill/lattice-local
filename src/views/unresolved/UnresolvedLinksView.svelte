<script lang="ts">
  // NAV-04: vault-wide unresolved link targets with counts and sources. All text is interpolated.
  import { onDestroy } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import { createNoteForLink } from "../../app/link-commands";
  import { useVersion } from "../../model/bridge.svelte";
  import type { SidebarPanelProps } from "../sidebar/registry";
  import { unresolvedAggregate } from "./unresolved-model";

  let { services }: SidebarPanelProps = $props();
  // svelte-ignore state_referenced_locally
  const { metadataCache, workspace, vault } = services;
  const cacheVersion = useVersion(metadataCache, ["resolved", "changed", "deleted"]);
  onDestroy(() => cacheVersion.dispose());

  const expanded = new SvelteSet<string>();

  const model = $derived.by(() => {
    void cacheVersion.current;
    if (!metadataCache.isReady) return { kind: "indexing" as const };
    return { kind: "ready" as const, rows: unresolvedAggregate(metadataCache.unresolvedLinks) };
  });

  function toggle(key: string) {
    if (expanded.has(key)) expanded.delete(key);
    else expanded.add(key);
  }

  function openSource(path: string, e: MouseEvent) {
    const file = vault.getFileByPath(path);
    if (file) void workspace.openFile(file, { newLeaf: e.metaKey || e.ctrlKey });
  }

  async function create(linktext: string, sourcePath: string) {
    const file = await createNoteForLink({ vault }, linktext, sourcePath);
    if (file) await workspace.openFile(file);
  }
</script>

<div class="lattice-links-panel" data-testid="unresolved-panel">
  {#if model.kind === "indexing"}
    <p class="lattice-links-empty">Indexing...</p>
  {:else if model.rows.length === 0}
    <p class="lattice-links-empty">No unresolved links</p>
  {:else}
    <ul class="lattice-links-list">
      {#each model.rows as row (row.linktext.toLowerCase())}
        {@const key = row.linktext.toLowerCase()}
        <li>
          <div class="lattice-links-row unresolved">
            <button
              type="button"
              class="twisty"
              aria-expanded={expanded.has(key)}
              aria-label="Toggle sources for {row.linktext}"
              onclick={() => toggle(key)}>{expanded.has(key) ? "▾" : "▸"}</button
            >
            <span class="name" data-testid="unresolved-name">{row.linktext}</span>
            <span class="count" data-testid="unresolved-total">{row.total}</span>
            <button type="button" class="action" onclick={() => create(row.linktext, row.sources[0]?.path ?? "")}
              >Create note</button
            >
          </div>
          {#if expanded.has(key)}
            <ul class="lattice-links-context">
              {#each row.sources as s (s.path)}
                <li><button type="button" onclick={(e) => openSource(s.path, e)}>{s.path} ({s.count})</button></li>
              {/each}
            </ul>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</div>
