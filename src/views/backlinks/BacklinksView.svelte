<script lang="ts">
  // NAV-03: notes linking to the active note, with lazily loaded line context. All text is interpolated.
  import { onDestroy } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import { useVersion } from "../../model/bridge.svelte";
  import type { SidebarPanelProps } from "../sidebar/registry";
  import { backlinksFor, displayName, lineContexts, type LineContext } from "./backlinks-model";

  let { services }: SidebarPanelProps = $props();
  // svelte-ignore state_referenced_locally
  const { metadataCache, workspace, vault } = services;
  const cacheVersion = useVersion(metadataCache, ["resolved", "changed", "deleted"]);
  const activeVersion = useVersion(workspace, ["active-leaf-change", "file-open"]);
  onDestroy(() => {
    cacheVersion.dispose();
    activeVersion.dispose();
  });

  const expanded = new SvelteSet<string>();
  let contexts = $state<Record<string, LineContext[]>>({});

  const model = $derived.by(() => {
    void cacheVersion.current;
    void activeVersion.current;
    const file = workspace.getActiveFile();
    if (!file) return { kind: "none" as const };
    if (!metadataCache.isReady) return { kind: "indexing" as const };
    return { kind: "ready" as const, path: file.path, items: backlinksFor(metadataCache, file.path) };
  });

  // Re-read context for expanded rows whenever the index changes (the read is cached by the vault).
  $effect(() => {
    void cacheVersion.current;
    if (model.kind !== "ready") return;
    for (const item of model.items) {
      if (!expanded.has(item.sourcePath)) continue;
      const file = vault.getFileByPath(item.sourcePath);
      if (!file) continue;
      void vault
        .cachedRead(file)
        .then((text) => {
          contexts[item.sourcePath] = lineContexts(text, item.links);
        })
        .catch(() => undefined);
    }
  });

  function toggle(path: string) {
    if (expanded.has(path)) expanded.delete(path);
    else expanded.add(path);
  }

  function open(path: string, e: MouseEvent | KeyboardEvent, line?: number) {
    const file = vault.getFileByPath(path);
    if (!file) return;
    void workspace.openFile(file, { newLeaf: e.metaKey || e.ctrlKey, ...(line !== undefined ? { line, col: 0 } : {}) });
  }
</script>

<div class="lattice-links-panel" data-testid="backlinks-panel">
  {#if model.kind === "none"}
    <p class="lattice-links-empty">No note open</p>
  {:else if model.kind === "indexing"}
    <p class="lattice-links-empty">Indexing...</p>
  {:else if model.items.length === 0}
    <p class="lattice-links-empty">No backlinks found</p>
  {:else}
    <ul class="lattice-links-list">
      {#each model.items as item (item.sourcePath)}
        <li>
          <div class="lattice-links-row">
            <button
              type="button"
              class="twisty"
              aria-expanded={expanded.has(item.sourcePath)}
              aria-label="Toggle context for {displayName(item.sourcePath)}"
              onclick={() => toggle(item.sourcePath)}>{expanded.has(item.sourcePath) ? "▾" : "▸"}</button
            >
            <button type="button" class="name" title={item.sourcePath} onclick={(e) => open(item.sourcePath, e)}
              >{displayName(item.sourcePath)}</button
            >
            <span class="count">{item.count}</span>
          </div>
          {#if expanded.has(item.sourcePath)}
            <ul class="lattice-links-context">
              {#each contexts[item.sourcePath] ?? [] as c (c.line)}
                <li><button type="button" onclick={(e) => open(item.sourcePath, e, c.line)}>{c.text}</button></li>
              {/each}
            </ul>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</div>
