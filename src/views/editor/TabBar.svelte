<script lang="ts">
  import type { SaveState } from "../../editor/save";
  import { MarkdownViewModel, type WorkspaceLeaf } from "../../app/Workspace";

  let {
    leaves,
    active,
    activePane = true,
    onactivate,
    onclose,
  }: {
    leaves: WorkspaceLeaf[];
    active: WorkspaceLeaf | null;
    /** False for tab bars of panes other than the focused one (their selected tab is dimmed). */
    activePane?: boolean;
    onactivate: (leaf: WorkspaceLeaf) => void;
    onclose: (leaf: WorkspaceLeaf) => void;
  } = $props();

  // Bumped whenever any open buffer's save state changes, so markers re-derive.
  let saveTick = $state(0);

  $effect(() => {
    const offs: (() => void)[] = [];
    for (const leaf of leaves) {
      if (leaf.view instanceof MarkdownViewModel) {
        offs.push(
          leaf.view.entry.save.onChange(() => {
            saveTick += 1;
          }),
        );
      }
    }
    return () => offs.forEach((off) => off());
  });

  function stateOf(leaf: WorkspaceLeaf): SaveState | null {
    void saveTick;
    return leaf.view instanceof MarkdownViewModel ? leaf.view.entry.save.state : null;
  }
</script>

<div class="lattice-tabbar" role="tablist" data-testid="tab-bar">
  {#each leaves as leaf (leaf.id)}
    {@const st = stateOf(leaf)}
    <div
      class="lattice-tab"
      class:active={leaf === active}
      class:inactive-pane={leaf === active && !activePane}
      role="tab"
      tabindex="0"
      aria-selected={leaf === active}
      data-testid="tab"
      onclick={() => onactivate(leaf)}
      onkeydown={(e) => {
        if (e.key === "Enter" || e.key === " ") onactivate(leaf);
      }}
      onauxclick={(e) => {
        if (e.button === 1) {
          e.preventDefault();
          onclose(leaf);
        }
      }}
    >
      <span data-testid="tab-title">{leaf.file?.basename ?? "New tab"}</span>
      {#if st === "conflict"}
        <span class="dot conflict" data-testid="tab-conflict" title="Conflict">&#9679;</span>
      {:else if st === "dirty" || st === "saving"}
        <span class="dot" data-testid="tab-dirty" title="Unsaved changes">&#9679;</span>
      {/if}
      <button
        type="button"
        aria-label="Close tab"
        data-testid="tab-close"
        onclick={(e) => {
          e.stopPropagation();
          onclose(leaf);
        }}>&times;</button
      >
    </div>
  {/each}
</div>
