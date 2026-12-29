<script lang="ts">
  // Connectors settings: list, add, edit, remove and test brains. Opens on uiBus "openConnectors".
  // Brain names and endpoints are untrusted and rendered as text only; endpoints are shown as origins.
  import { onMount } from "svelte";
  import { uiBus } from "../../../app/ui-bus";
  import { listBrainPresets, listBrainQueue, listBrains, removeBrain, testBrainConnection } from "../../../ipc/brain";
  import type { BrainSummary, Health, PresetSummary } from "../../../ipc/brain-types";
  import Modal from "../../Modal.svelte";
  import { displayEndpoint, healthLabel, sortBrains } from "../brain-model";
  import StatusChip from "../StatusChip.svelte";
  import BrainForm from "./BrainForm.svelte";
  import SlotMapping from "./SlotMapping.svelte";
  import { describeError } from "./connectors-model";

  let open = $state(false);
  let brains = $state.raw<BrainSummary[]>([]);
  let presets = $state.raw<PresetSummary[]>([]);
  let view = $state<{ kind: "list" } | { kind: "form"; brain: BrainSummary | null }>({ kind: "list" });
  let removing = $state<{ brain: BrainSummary; queued: number } | null>(null);
  let tested = $state<Record<string, string>>({});
  let error = $state<string | null>(null);

  async function refresh() {
    try {
      brains = sortBrains(await listBrains());
    } catch (e) {
      error = describeError(e);
    }
    // Tell the brain panel (and anything else) the set of brains or their credential flag changed.
    uiBus.trigger("brainsChanged");
  }

  async function show() {
    if (open) return;
    open = true;
    view = { kind: "list" };
    removing = null;
    error = null;
    tested = {};
    try {
      presets = await listBrainPresets();
    } catch {
      presets = [];
    }
    await refresh();
  }

  onMount(() => {
    const ref = uiBus.on("openConnectors", () => void show());
    return () => uiBus.offref(ref);
  });

  function close() {
    open = false;
    view = { kind: "list" };
    removing = null;
  }

  async function askRemove(b: BrainSummary) {
    error = null;
    let queued = 0;
    try {
      queued = (await listBrainQueue(b.id)).filter((q) => q.state !== "sent").length;
    } catch {
      queued = 0;
    }
    removing = { brain: b, queued };
  }

  async function confirmRemove() {
    if (!removing) return;
    const id = removing.brain.id;
    removing = null;
    try {
      await removeBrain(id, true);
    } catch (e) {
      error = describeError(e);
    }
    await refresh();
  }

  async function test(b: BrainSummary) {
    error = null;
    try {
      const h = await testBrainConnection(b.id);
      tested = { ...tested, [b.id]: healthLabel(h.state) };
    } catch (e) {
      tested = { ...tested, [b.id]: describeError(e) };
    }
    await refresh();
  }

  const healthOf = (b: BrainSummary): Health => b.health;
</script>

{#if open}
  <Modal label="Connectors" onclose={close} class="lattice-connectors">
    <div data-testid="connectors-modal">
      {#if view.kind === "form"}
        <BrainForm brain={view.brain} {presets} onchanged={() => void refresh()} onclose={() => (view = { kind: "list" })} />
        {#if view.brain}
          {#key view.brain.id}<SlotMapping brain={view.brain} />{/key}
        {/if}
      {:else}
        <h2>Connectors</h2>
        {#if brains.length === 0}
          <p data-testid="connectors-empty">No brains configured</p>
        {:else}
          <ul class="lattice-connectors-list" data-testid="connectors-list">
            {#each brains as b (b.id)}
              <li data-testid="connectors-item">
                <strong data-testid="connectors-name">{b.name}</strong>
                {#if b.transport === "stdio"}<span class="lattice-connectors-badge" data-testid="connectors-badge">Local program</span>{/if}
                <span data-testid="connectors-origin">{b.transport === "stdio" ? b.endpoint : displayEndpoint(b.endpoint)}</span>
                <StatusChip health={healthOf(b)} testid="connectors-health" />
                <span data-testid="connectors-cred">{b.auth === "none" ? "No credential needed" : b.hasCredential ? "Credential saved" : "No credential"}</span>
                {#if tested[b.id]}<span data-testid="connectors-test-result">{tested[b.id]}</span>{/if}
                <span class="lattice-connectors-row">
                  <button type="button" data-testid="connectors-test" onclick={() => void test(b)}>Test connection</button>
                  <button type="button" data-testid="connectors-edit" onclick={() => (view = { kind: "form", brain: b })}>Edit</button>
                  <button type="button" data-testid="connectors-remove" onclick={() => void askRemove(b)}>Remove</button>
                </span>
              </li>
            {/each}
          </ul>
        {/if}
        {#if removing}
          <div role="alertdialog" aria-label="Confirm removal" data-testid="connectors-remove-confirm">
            <p>
              Remove {removing.brain.name}? Its saved credential will be deleted.
              {#if removing.queued > 0}{removing.queued} queued {removing.queued === 1 ? "write" : "writes"} will be discarded.{/if}
            </p>
            <button type="button" data-testid="connectors-remove-yes" onclick={() => void confirmRemove()}>Remove</button>
            <button type="button" data-testid="connectors-remove-no" onclick={() => (removing = null)}>Cancel</button>
          </div>
        {/if}
        {#if error}<p role="alert" data-testid="connectors-error">{error}</p>{/if}
        <div class="lattice-connectors-row">
          <button type="button" data-testid="connectors-add" onclick={() => (view = { kind: "form", brain: null })}>Add brain</button>
          <button type="button" data-testid="connectors-close" onclick={close}>Close</button>
        </div>
      {/if}
    </div>
  </Modal>
{/if}

<style>
  .lattice-connectors-list {
    list-style: none;
    padding: 0;
    margin: 0 0 8px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .lattice-connectors-list li {
    display: flex;
    flex-direction: column;
    gap: 2px;
    overflow-wrap: anywhere;
  }
  .lattice-connectors-row {
    display: flex;
    gap: 6px;
  }
  h2 {
    margin: 0 0 8px;
    font-size: 1.1em;
  }
</style>
