<script lang="ts">
  // Mounts a plugin-built `containerEl` into a Lattice pane or right-sidebar tab (Pattern 5).
  //
  // The leaf's `view` is the plugin's OWN ItemView/TextFileView instance (so `instanceof` works).
  // The registry already instantiated it + called onOpen; this host only attaches the prebuilt DOM
  // (`view.containerEl`) into the pane and tears it down on unmount (onClose + Component.unload),
  // which feeds Pattern 4's kill substrate. No reactive wrapping of the view (Pitfall 6): the view
  // owns imperative DOM, exactly the Svelte-over-imperative-DOM model the project uses.
  import { onMount } from "svelte";
  import type { WorkspaceLeaf } from "../../app/Workspace";

  let { leaf }: { leaf: WorkspaceLeaf } = $props();

  let host: HTMLDivElement;

  /** The hosted view exposes a prebuilt containerEl + teardown hooks; typed structurally. */
  interface HostedViewDom {
    containerEl?: HTMLElement;
    onClose?(): Promise<void> | void;
    unload?(): void;
  }

  onMount(() => {
    const view = leaf.view as unknown as HostedViewDom | null;
    const el = view?.containerEl;
    // Hosting a plugin's prebuilt DOM is, by definition, direct DOM manipulation at the pane
    // boundary — the one sanctioned place for it (Pattern 5). `host` holds no Svelte-rendered
    // children, so attaching/detaching the plugin's containerEl cannot desync the runtime.
    // eslint-disable-next-line svelte/no-dom-manipulating
    if (el && host) host.appendChild(el);
    return () => {
      void Promise.resolve(view?.onClose?.()).catch(() => undefined);
      try {
        view?.unload?.();
      } catch {
        // teardown must never throw (PLGN-07)
      }
      // eslint-disable-next-line svelte/no-dom-manipulating
      if (el && el.parentNode === host) host.removeChild(el);
    };
  });
</script>

<div class="lattice-plugin-view-host" data-testid="plugin-view-host" bind:this={host}></div>
