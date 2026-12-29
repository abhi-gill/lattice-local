<script lang="ts">
  // Per-brain slot mapping editor. Tool names, descriptions and schemas come from the brain and are untrusted:
  // text nodes only (D-15). Hard rules (D-06):
  //  - options in the tool select come only from THIS brain's own discovered tools;
  //  - a suggested READ mapping can be confirmed with one click (not confirmed as a write);
  //  - the remember slot is never accepted from a suggestion; choosing a tool shows its name, description and
  //    input schema and requires a checkbox naming the brain before Save enables.
  import { onMount } from "svelte";
  import { getBrainCapabilities, setBrainSlot } from "../../../ipc/brain";
  import type { BrainSummary, CapabilityProfile, Slot, SlotResolution } from "../../../ipc/brain-types";
  import { formatSchema, SLOT_LABEL, SLOT_ORDER, sanitizeForDisplay, slotErrorMessage, sourceLabel } from "../pages-model";

  let { brain, profile: initial = null }: { brain: BrainSummary; profile?: CapabilityProfile | null } = $props();

  // svelte-ignore state_referenced_locally
  const brainId = brain.id;
  // svelte-ignore state_referenced_locally
  const brainName = brain.name;
  // svelte-ignore state_referenced_locally
  let profile = $state.raw<CapabilityProfile | null>(initial);
  let loaded = $state(false);
  let busy = $state(false);
  let error = $state<string | null>(null);
  let pending = $state<{ tool: string } | null>(null);
  let acknowledged = $state(false);

  const rows = $derived.by(() => {
    const by = new Map<Slot, SlotResolution>((profile?.slots ?? []).map((s) => [s.slot, s]));
    return SLOT_ORDER.map((slot) => by.get(slot) ?? { slot, tool: null, source: "none" as const, confirmed: false });
  });
  const toolNames = $derived((profile?.tools ?? []).map((t) => t.name));
  const pendingTool = $derived(pending ? (profile?.tools.find((t) => t.name === pending!.tool) ?? null) : null);

  async function reload() {
    try {
      profile = await getBrainCapabilities(brainId);
    } catch (e) {
      error = slotErrorMessage(e);
    } finally {
      loaded = true;
    }
  }
  onMount(() => void reload());

  async function apply(slot: Slot, tool: string | null, confirmed: boolean) {
    busy = true;
    error = null;
    try {
      profile = await setBrainSlot(brainId, slot, tool, confirmed);
    } catch (e) {
      error = slotErrorMessage(e);
    }
    try {
      profile = await getBrainCapabilities(brainId);
    } catch {
      // keep what setBrainSlot returned
    }
    busy = false;
  }

  function confirmSuggestion(r: SlotResolution) {
    if (r.slot === "remember" || r.source !== "suggested" || !r.tool) return;
    void apply(r.slot, r.tool, false);
  }

  function choose(slot: Slot, tool: string) {
    error = null;
    if (slot === "remember") {
      if (tool === "") {
        pending = null;
        void apply(slot, null, false); // clearing the write mapping needs no confirmation
        return;
      }
      acknowledged = false;
      pending = { tool };
      return;
    }
    void apply(slot, tool === "" ? null : tool, false);
  }

  function cancelRemember() {
    pending = null;
    acknowledged = false;
  }

  async function saveRemember() {
    if (!pending || !acknowledged) return;
    const tool = pending.tool;
    pending = null;
    acknowledged = false;
    await apply("remember", tool, true);
  }
</script>

<section class="lattice-slots" data-testid="slot-mapping" aria-label="Slot mapping for {brainName}">
  <h3>Slot mapping</h3>
  {#if !loaded}
    <p class="lattice-slots-note">Loading</p>
  {:else if !profile || (profile.tools.length === 0 && profile.slots.length === 0)}
    <p class="lattice-slots-note" data-testid="slot-empty">Connect this brain to discover its tools and map slots.</p>
  {:else}
    <ul class="lattice-slots-list" data-testid="slot-list">
      {#each rows as r (r.slot)}
        <li data-testid="slot-row" data-slot={r.slot} data-source={r.source}>
          <span class="lattice-slots-name" data-testid="slot-name">{SLOT_LABEL[r.slot]}</span>
          <span data-testid="slot-tool">{r.tool ? sanitizeForDisplay(r.tool) : "none"}</span>
          <span class="lattice-slots-badge" data-testid="slot-source">{sourceLabel(r.source)}</span>
          {#if r.source === "suggested" && r.slot !== "remember" && r.tool}
            <button type="button" data-testid="slot-confirm" disabled={busy} onclick={() => confirmSuggestion(r)}>Confirm</button>
          {/if}
          <select aria-label="Tool for {SLOT_LABEL[r.slot]}" data-testid="slot-select" disabled={busy} value={r.tool ?? ""} onchange={(e) => choose(r.slot, e.currentTarget.value)}>
            <option value="">None</option>
            {#each toolNames as n (n)}
              <option value={n} selected={n === r.tool}>{sanitizeForDisplay(n)}</option>
            {/each}
          </select>
        </li>
      {/each}
    </ul>
  {/if}

  {#if pending}
    <div role="alertdialog" aria-label="Confirm remember tool" class="lattice-slots-confirm" data-testid="slot-remember-confirm">
      <p>
        Remember saves data. Tool: <strong data-testid="slot-remember-tool">{sanitizeForDisplay(pending.tool)}</strong>
      </p>
      {#if pendingTool?.description}<p data-testid="slot-remember-desc">{sanitizeForDisplay(pendingTool.description)}</p>{/if}
      <p class="lattice-slots-note">Input schema</p>
      <pre data-testid="slot-remember-schema">{formatSchema(pendingTool?.inputSchema)}</pre>
      <label>
        <input type="checkbox" data-testid="slot-remember-ack" bind:checked={acknowledged} />
        I confirm this tool saves data to {brainName}
      </label>
      <div class="lattice-slots-actions">
        <button type="button" data-testid="slot-remember-save" disabled={!acknowledged || busy} onclick={() => void saveRemember()}>Save</button>
        <button type="button" data-testid="slot-remember-cancel" onclick={cancelRemember}>Cancel</button>
      </div>
    </div>
  {/if}
  {#if error}<p role="alert" class="lattice-slots-note" data-testid="slot-error">{error}</p>{/if}
</section>

<style>
  .lattice-slots h3 {
    margin: 8px 0 4px;
    font-size: 1em;
  }
  .lattice-slots-list {
    list-style: none;
    padding: 0;
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .lattice-slots-list li {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: center;
    overflow-wrap: anywhere;
  }
  .lattice-slots-name {
    font-weight: 600;
    min-width: 5em;
  }
  .lattice-slots-badge {
    font-size: 0.75em;
    border: 1px solid currentColor;
    border-radius: 3px;
    padding: 0 4px;
    opacity: 0.8;
  }
  .lattice-slots-note {
    margin: 0;
    font-size: 0.8em;
    opacity: 0.75;
  }
  .lattice-slots-confirm {
    border: 1px solid currentColor;
    border-radius: 4px;
    padding: 6px;
    margin-top: 6px;
  }
  .lattice-slots-confirm pre {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    max-height: 12em;
    overflow: auto;
    font-size: 0.8em;
  }
  .lattice-slots-actions {
    display: flex;
    gap: 6px;
  }
</style>
