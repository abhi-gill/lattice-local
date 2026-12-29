<script lang="ts">
  // NAV-04: links in the active note with resolved / unresolved status. All text is interpolated.
  import { onDestroy } from "svelte";
  import { createNoteForLink } from "../../app/link-commands";
  import { useVersion } from "../../model/bridge.svelte";
  import type { SidebarPanelProps } from "../sidebar/registry";
  import { outgoingFor, type OutgoingLink } from "./outgoing-model";

  let { services }: SidebarPanelProps = $props();
  // svelte-ignore state_referenced_locally
  const { metadataCache, workspace, vault } = services;
  const cacheVersion = useVersion(metadataCache, ["resolved", "changed", "deleted"]);
  const activeVersion = useVersion(workspace, ["active-leaf-change", "file-open"]);
  onDestroy(() => {
    cacheVersion.dispose();
    activeVersion.dispose();
  });

  const model = $derived.by(() => {
    void cacheVersion.current;
    void activeVersion.current;
    const file = workspace.getActiveFile();
    if (!file) return { kind: "none" as const };
    if (!metadataCache.isReady) return { kind: "indexing" as const };
    return { kind: "ready" as const, path: file.path, items: outgoingFor(metadataCache, file) };
  });

  async function open(item: OutgoingLink, sourcePath: string, e: MouseEvent) {
    let file = item.destPath ? vault.getFileByPath(item.destPath) : null;
    if (!file) file = await createNoteForLink({ vault }, item.linktext, sourcePath);
    if (file) await workspace.openFile(file, { newLeaf: e.metaKey || e.ctrlKey });
  }
</script>

<div class="lattice-links-panel" data-testid="outgoing-panel">
  {#if model.kind === "none"}
    <p class="lattice-links-empty">No note open</p>
  {:else if model.kind === "indexing"}
    <p class="lattice-links-empty">Indexing...</p>
  {:else if model.items.length === 0}
    <p class="lattice-links-empty">No outgoing links</p>
  {:else}
    <ul class="lattice-links-list">
      {#each model.items as item (item.destPath ?? `?${item.linktext}`)}
        <li>
          <div class="lattice-links-row" class:unresolved={item.destPath === null}>
            <button
              type="button"
              class="name"
              data-status={item.destPath === null ? "unresolved" : "resolved"}
              title={item.destPath ?? `${item.linktext} (unresolved)`}
              onclick={(e) => open(item, model.kind === "ready" ? model.path : "", e)}
              >{item.destPath === null ? item.linktext : item.displayText}</button
            >
            {#if item.destPath === null}<span class="badge">unresolved</span>{/if}
            <span class="count">{item.count}</span>
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</div>
