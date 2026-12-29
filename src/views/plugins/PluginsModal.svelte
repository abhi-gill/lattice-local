<script lang="ts">
  // Settings > Community plugins. Opens on uiBus "openPlugins" (command-palette entry, 05-22 B3).
  // This is the app-shell mount point that makes the 05-18 Settings>Plugins panel REACHABLE in the
  // running app: the curated, hash-pinned set, install/activate/deactivate, and native-confirmed
  // grant toggles with honest consent copy (D-01/D-06). The panel itself lives in the plugin-host
  // shim zone (PluginsSettings.svelte); this wrapper only supplies the modal chrome and open/close.
  import { onMount } from "svelte";
  import { uiBus } from "../../app/ui-bus";
  import Modal from "../Modal.svelte";
  import PluginsSettings from "../../plugin-host/views/PluginsSettings.svelte";

  let open = $state(false);

  onMount(() => {
    const ref = uiBus.on("openPlugins", () => (open = true));
    return () => uiBus.offref(ref);
  });

  function close() {
    open = false;
  }
</script>

{#if open}
  <Modal label="Community plugins" onclose={close} class="lattice-plugins-modal">
    <div data-testid="plugins-modal">
      <PluginsSettings />
      <div class="lattice-plugins-modal-foot">
        <button type="button" data-testid="plugins-close" onclick={close}>Close</button>
      </div>
    </div>
  </Modal>
{/if}

<style>
  .lattice-plugins-modal-foot {
    display: flex;
    justify-content: flex-end;
    margin-top: var(--size-4-2, 8px);
  }
</style>
