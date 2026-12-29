<script lang="ts">
  // Remember dialog: saves text to EXACTLY ONE brain that the user picks (BRAIN-07, D-06). The dialog owns its target
  // id; the active brain is never read. Brain names, receipts and errors are text nodes only.
  import { onMount } from "svelte";
  import { uiBus } from "../../../app/ui-bus";
  import { brainRemember, getBrainCapabilities, listBrains } from "../../../ipc/brain";
  import type { CapabilityProfile } from "../../../ipc/brain-types";
  import Modal from "../../Modal.svelte";
  import { sortBrains } from "../brain-model";
  import { MAX_REMEMBER_CHARS, confirmLabel, eligibleTargets, initialSelection, receiptText, rememberError, textProblem, type Target } from "./remember-model";

  let open = $state(false);
  let loading = $state(false);
  let targets = $state.raw<Target[]>(noTargets());
  let selectedBrainId = $state<string | null>(null);
  let text = $state("");
  let title = $state("");
  let busy = $state(false);
  let receipt = $state<string | null>(null);
  let error = $state<string | null>(null);

  function noTargets(): Target[] {
    return Array.from<Target>({ length: 0 });
  }

  const selected = $derived(targets.find((t) => t.brain.id === selectedBrainId && t.eligible)?.brain ?? null);
  const problem = $derived(textProblem(text));
  const canSave = $derived(!busy && selected !== null && problem === null);
  const count = $derived([...text].length);

  async function show() {
    if (open) return;
    open = true;
    loading = true;
    text = "";
    title = "";
    receipt = null;
    error = null;
    selectedBrainId = null;
    targets = noTargets();
    try {
      const brains = sortBrains(await listBrains());
      const profiles: Record<string, CapabilityProfile | undefined> = {};
      await Promise.all(
        brains.map(async (b) => {
          profiles[b.id] = await getBrainCapabilities(b.id).catch(() => undefined);
        }),
      );
      targets = eligibleTargets(brains, profiles);
      selectedBrainId = initialSelection(targets);
    } catch (e) {
      error = rememberError(e);
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    const ref = uiBus.on("openRemember", () => void show());
    return () => uiBus.offref(ref);
  });

  function close() {
    open = false;
  }

  async function save() {
    if (!canSave || !selected) return;
    // Read the dialog's own choice once; nothing after this point can retarget the request.
    const target: string = selected.id;
    const body = text;
    const heading = title.trim() === "" ? null : title.trim();
    busy = true;
    error = null;
    receipt = null;
    try {
      const r = await brainRemember(target, body, heading);
      receipt = receiptText(r.state, r.brainName);
      text = "";
      title = "";
    } catch (e) {
      error = rememberError(e);
    } finally {
      busy = false;
    }
  }
</script>

{#if open}
  <Modal label="Remember" onclose={close} class="lattice-remember">
    <div data-testid="remember-modal">
      <h2>Remember</h2>
      {#if loading}
        <p>Loading brains</p>
      {:else if targets.length === 0}
        <p data-testid="remember-empty">No brains configured</p>
      {:else}
        <fieldset class="lattice-remember-targets" data-testid="remember-targets">
          <legend>Save to which brain?</legend>
          {#each targets as t (t.brain.id)}
            <label data-testid="remember-target" data-eligible={t.eligible}>
              <input
                type="radio"
                name="remember-target"
                value={t.brain.id}
                disabled={!t.eligible}
                checked={selectedBrainId === t.brain.id}
                onchange={() => (selectedBrainId = t.brain.id)}
                data-testid="remember-radio"
              />
              <span data-testid="remember-target-name">{t.brain.name}</span>
              {#if !t.eligible}<span data-testid="remember-reason">{t.reason}</span>{/if}
            </label>
          {/each}
        </fieldset>
        <input type="text" aria-label="Title (optional)" placeholder="Title (optional)" maxlength="200" bind:value={title} data-testid="remember-title" />
        <textarea aria-label="Text to remember" rows="6" bind:value={text} data-autofocus data-testid="remember-text"></textarea>
        <p class="lattice-remember-count" data-testid="remember-count">{count} / {MAX_REMEMBER_CHARS}</p>
        {#if receipt}<p role="status" data-testid="remember-receipt">{receipt}</p>{/if}
      {/if}
      {#if error}<p role="alert" data-testid="remember-error">{error}</p>{/if}
      <div class="lattice-remember-row">
        <button type="button" disabled={!canSave} onclick={() => void save()} data-testid="remember-save">{confirmLabel(selected)}</button>
        <button type="button" onclick={close} data-testid="remember-close">Close</button>
      </div>
    </div>
  </Modal>
{/if}

<style>
  .lattice-remember-targets {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 0 0 8px;
  }
  .lattice-remember-targets label {
    display: flex;
    gap: 6px;
    align-items: baseline;
    overflow-wrap: anywhere;
  }
  .lattice-remember-targets [data-eligible="false"] {
    opacity: 0.6;
  }
  textarea {
    width: 100%;
    box-sizing: border-box;
  }
  .lattice-remember-count {
    margin: 2px 0;
    font-size: 0.8em;
    opacity: 0.75;
  }
  .lattice-remember-row {
    display: flex;
    gap: 6px;
  }
  h2 {
    margin: 0 0 8px;
    font-size: 1.1em;
  }
</style>
