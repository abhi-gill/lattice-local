<script lang="ts">
  // SYNC-03/04, D-08: end-to-end encryption + the SHOW-ONCE recovery kit.
  //  - "Enable E2E" calls sync_e2e_enable, which returns the passphrase-wrapped age identity (ciphertext).
  //    It is displayed EXACTLY ONCE with an explicit "store this now — it will not be shown again" warning,
  //    held only in this component's local state, and dropped when the user acknowledges. It is NEVER put on
  //    the store and NEVER re-fetched (threat T-03-17-2). `wrapped_identity` is bytes (shown base64), not a bare key.
  //  - The recovery form re-enters a saved kit + passphrase on a new device (sync_recover).
  // Honest copy: E2E path-encryption applies to the CUSTOM backend only (D-06); the git provider syncs
  // plaintext (D-11) and v1 leaks file count/size/timing metadata (D-12) — stated in ProviderSettings.
  import { onDestroy, onMount } from "svelte";
  import { getSyncStore } from "./sync-store";
  import type { RecoveryKit } from "../../ipc/sync";

  const store = getSyncStore();
  let rev = $state(0);
  const unsub = store.subscribe(() => rev++);
  onMount(() => void store.load());
  onDestroy(unsub);

  // Local, transient: the show-once kit. Lives here only until acknowledged; never on the store.
  let shownKit = $state<RecoveryKit | null>(null);
  let busy = $state(false);
  let error = $state<string | null>(null);

  // Recovery entry.
  let recoverOpen = $state(false);
  let kitText = $state("");
  let passphrase = $state("");
  let recovered = $state(false);

  const e2e = $derived.by(() => {
    void rev;
    return store.e2e;
  });

  function kitBase64(kit: RecoveryKit): string {
    let s = "";
    for (const b of kit.wrapped_identity) s += String.fromCharCode(b & 0xff);
    return btoa(s);
  }

  async function enable() {
    error = null;
    busy = true;
    try {
      // The ONLY secret-bearing value the sync surface returns (D-08). Kept local, shown once, then dropped.
      shownKit = await store.enableE2e();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  function acknowledge() {
    // Drop the kit. It cannot be shown again — the user was warned to save it.
    shownKit = null;
  }

  async function doRecover() {
    error = null;
    busy = true;
    try {
      await store.recover(kitText, passphrase);
      recovered = true;
      // Clear the secret inputs the moment recovery succeeds.
      kitText = "";
      passphrase = "";
      recoverOpen = false;
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<section class="lattice-recovery" data-testid="recovery-kit">
  <h3>End-to-end encryption</h3>
  <p class="status" data-testid="e2e-status">
    {#if e2e?.enabled}
      Enabled{e2e.device_enrolled ? " · this device is enrolled" : ""}.
    {:else}
      Not enabled. When enabled, your notes are encrypted with an age key before they leave this device
      (custom backend only).
    {/if}
  </p>

  {#if shownKit}
    <div class="kit-once" role="alert" data-testid="recovery-kit-shown">
      <p class="warn" data-testid="recovery-kit-warning">
        <strong>Save this recovery kit now. It is shown only once and cannot be shown again.</strong>
        Without it, a lost device means lost access to your encrypted notes.
      </p>
      <label>
        Passphrase + header
        <textarea readonly rows="3" data-testid="recovery-kit-header">{shownKit.header}</textarea>
      </label>
      <label>
        Recovery kit (store alongside the passphrase)
        <textarea readonly rows="3" data-testid="recovery-kit-blob">{kitBase64(shownKit)}</textarea>
      </label>
      <button type="button" data-testid="recovery-kit-ack" onclick={acknowledge}>I have saved it — hide</button>
    </div>
  {:else if !e2e?.enabled}
    <button type="button" data-testid="e2e-enable" disabled={busy} onclick={() => void enable()}>Enable end-to-end encryption</button>
  {/if}

  <div class="recover">
    <button type="button" data-testid="recovery-open" onclick={() => (recoverOpen = !recoverOpen)}>
      Recover on a new device
    </button>
    {#if recoverOpen}
      <form
        data-testid="recovery-form"
        onsubmit={(e) => {
          e.preventDefault();
          void doRecover();
        }}
      >
        <label>
          Recovery kit
          <textarea bind:value={kitText} rows="3" data-testid="recovery-input-kit" placeholder="Paste your saved recovery kit"></textarea>
        </label>
        <label>
          Passphrase
          <input type="password" bind:value={passphrase} data-testid="recovery-input-passphrase" placeholder="Recovery passphrase" />
        </label>
        <button type="submit" data-testid="recovery-submit" disabled={busy || !kitText || !passphrase}>Recover</button>
      </form>
    {/if}
    {#if recovered}<p data-testid="recovery-done">Recovery complete — this device can now decrypt your notes.</p>{/if}
  </div>

  {#if error}<p role="alert" data-testid="recovery-error">{error}</p>{/if}
</section>

<style>
  .lattice-recovery {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .kit-once {
    border: 1px solid #d6a13a;
    border-radius: 6px;
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .warn {
    margin: 0;
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 0.9em;
  }
  textarea {
    width: 100%;
    font-family: monospace;
    resize: vertical;
  }
  .recover {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .status {
    margin: 0;
  }
  h3 {
    margin: 0;
    font-size: 1em;
  }
</style>
