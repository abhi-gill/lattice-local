<script lang="ts">
  // Recursive renderer for the workspace layout tree: a split lays its children out in a row
  // ("vertical" = side by side) or a column ("horizontal" = stacked) with draggable dividers; a tabs
  // group renders its tab bar and the active tab's view. `version` is the workspace's event counter,
  // read so Svelte re-derives from the plain (non-reactive) model objects.
  import SplitContainer from "./SplitContainer.svelte";
  import {
    MarkdownViewModel,
    UnsupportedViewModel,
    WorkspaceSplit,
    WorkspaceTabs,
    type LayoutNode,
  } from "../../app/Workspace";
  import type { Services } from "../../app/services";
  import MarkdownView from "./MarkdownView.svelte";
  import TabBar from "./TabBar.svelte";
  import UnsupportedView from "./UnsupportedView.svelte";
  import PluginViewHost from "../../plugin-host/views/PluginViewHost.svelte";

  const MIN_PANE_PX = 160;

  let { node, services, version }: { node: LayoutNode; services: Services; version: number } = $props();
  const workspace = $derived(services.workspace);

  const split = $derived.by(() => {
    void version;
    return node instanceof WorkspaceSplit
      ? { dir: node.direction, children: [...node.children], sizes: [...node.sizes] }
      : null;
  });
  const pane = $derived.by(() => {
    void version;
    if (!(node instanceof WorkspaceTabs)) return null;
    return { leaves: [...node.children], shown: node.children[node.activeIndex] ?? null, active: workspace.activeLeaf };
  });

  let liveSizes = $state<number[] | null>(null);
  const sizes = $derived(liveSizes ?? split?.sizes ?? []);

  function drag(i: number, e: PointerEvent) {
    if (!(node instanceof WorkspaceSplit)) return;
    const handle = e.currentTarget as HTMLElement;
    const box = handle.parentElement as HTMLElement;
    const row = node.direction === "vertical";
    const total = row ? box.clientWidth : box.clientHeight;
    if (total <= 0) return;
    handle.setPointerCapture(e.pointerId);
    const start = row ? e.clientX : e.clientY;
    const base = [...node.sizes];
    const minFrac = Math.min(0.45, MIN_PANE_PX / total);
    const move = (ev: PointerEvent) => {
      const delta = ((row ? ev.clientX : ev.clientY) - start) / total;
      const pair = (base[i] ?? 0) + (base[i + 1] ?? 0);
      const a = Math.min(pair - minFrac, Math.max(minFrac, (base[i] ?? 0) + delta));
      const next = [...base];
      next[i] = a;
      next[i + 1] = pair - a;
      liveSizes = next;
    };
    const up = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      handle.removeEventListener("pointercancel", up);
      const done = liveSizes;
      liveSizes = null;
      if (done) workspace.setSplitSizes(node as WorkspaceSplit, done);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
    handle.addEventListener("pointercancel", up);
  }

  function dividerKey(i: number, e: KeyboardEvent) {
    if (!(node instanceof WorkspaceSplit)) return;
    const dec = node.direction === "vertical" ? "ArrowLeft" : "ArrowUp";
    const inc = node.direction === "vertical" ? "ArrowRight" : "ArrowDown";
    if (e.key !== dec && e.key !== inc) return;
    e.preventDefault();
    const next = [...node.sizes];
    const step = e.key === inc ? 0.03 : -0.03;
    const pair = (next[i] ?? 0) + (next[i + 1] ?? 0);
    const a = Math.min(pair - 0.1, Math.max(0.1, (next[i] ?? 0) + step));
    next[i] = a;
    next[i + 1] = pair - a;
    workspace.setSplitSizes(node, next);
  }
</script>

{#if split}
  <div class="lattice-split lattice-split-{split.dir}" data-testid="split" data-direction={split.dir}>
    {#each split.children as child, i (child)}
      <div class="lattice-split-child" style:flex="{sizes[i] ?? 1 / split.children.length} 1 0%">
        <SplitContainer node={child} {services} {version} />
      </div>
      {#if i < split.children.length - 1}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
        <div
          class="lattice-split-divider"
          role="separator"
          aria-orientation={split.dir === "vertical" ? "vertical" : "horizontal"}
          data-testid="split-divider"
          tabindex="0"
          onpointerdown={(e) => drag(i, e)}
          onkeydown={(e) => dividerKey(i, e)}
        ></div>
      {/if}
    {/each}
  </div>
{:else if pane}
  <div
    class="lattice-pane"
    data-testid="pane"
    onpointerdowncapture={() => {
      if (pane.shown && pane.shown !== workspace.activeLeaf) workspace.setActiveLeaf(pane.shown);
    }}
  >
    <TabBar
      leaves={pane.leaves}
      active={pane.shown}
      activePane={pane.shown !== null && pane.shown === pane.active}
      onactivate={(leaf) => workspace.setActiveLeaf(leaf)}
      onclose={(leaf) => void workspace.closeLeaf(leaf)}
    />
    {#if pane.shown?.view}
      {@const view = pane.shown.view}
      {#key `${pane.shown.id}:${view.file?.path ?? ""}`}
        {#if view instanceof MarkdownViewModel}
          <MarkdownView leaf={pane.shown} {services} />
        {:else if view instanceof UnsupportedViewModel}
          <UnsupportedView {view} />
        {:else}
          <!-- A hosted plugin view (05-12/05-14 convergence): the leaf.view is the plugin's own
               ItemView/TextFileView instance; PluginViewHost mounts its prebuilt containerEl here,
               so a real Obsidian plugin's view renders in the MAIN pane (Pattern 5). -->
          <PluginViewHost leaf={pane.shown} />
        {/if}
      {/key}
    {:else}
      <div class="lattice-empty" data-testid="workspace-empty">
        {pane.shown?.deferred ? "Loading..." : "Open a note from the file explorer"}
      </div>
    {/if}
  </div>
{/if}
