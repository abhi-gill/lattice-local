<script lang="ts">
  // Add/edit form. Every string shown here (names, endpoints, errors) is rendered as text; nothing is parsed as HTML.
  // The credential is write-only (D-03): it lives only in the local `credential` variable below, is never
  // prefilled, never passed to a prop, event, store, URL or console call, and is cleared in a finally block.
  import { onDestroy } from "svelte";
  import { addBrain, beginBrainOAuth, cancelBrainOAuth, clearBrainCredential, onBrainAuth, setBrainCredential, updateBrain } from "../../../ipc/brain";
  import { authPhaseText } from "../brain-model";
  import type { AuthPhase, BrainSummary, LocalScope, PresetSummary } from "../../../ipc/brain-types";
  import {
    describeError,
    draftFromBrain,
    draftFromPreset,
    draftToNewBrain,
    emptyDraft,
    endpointChangesOrigin,
    validateForm,
    type BrainDraft,
  } from "./connectors-model";

  let {
    brain = null,
    initial = null,
    presets,
    onchanged,
    onclose,
  }: {
    /** The brain being edited; null adds a new one. */
    brain?: BrainSummary | null;
    /** Prefill for a NEW brain (e.g. name + endpoint of a brain a fleet already uses). Never a credential. */
    initial?: Pick<Partial<BrainDraft>, "name" | "endpoint"> | null;
    presets: PresetSummary[];
    /** Called after any successful mutation so the host can refresh its list (carries no data). */
    onchanged: () => void;
    onclose: () => void;
  } = $props();

  // svelte-ignore state_referenced_locally
  let target = $state<BrainSummary | null>(brain);
  // svelte-ignore state_referenced_locally
  let draft = $state<BrainDraft>(brain ? draftFromBrain(brain) : { ...emptyDraft(), ...(initial ?? {}) });
  // svelte-ignore state_referenced_locally
  const original = brain?.endpoint ?? "";
  let presetChoice = $state("");
  let credential = $state("");
  let replacing = $state(false);
  let confirmOrigin = $state(false);
  let busy = $state(false);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);

  // Sign-in progress: only the phase word for THIS brain is kept; no other event field.
  let phase = $state<AuthPhase | null>(null);
  let disposed = false;
  let stopAuth: (() => void) | null = null;
  void onBrainAuth((e) => {
    if (target && e.brainId === target.id) {
      phase = e.phase;
      if (e.phase === "success") target = { ...target, hasCredential: true };
    }
  }).then((u) => (disposed ? u() : (stopAuth = u)));
  onDestroy(() => {
    disposed = true;
    stopAuth?.();
  });

  async function signIn() {
    if (!target) return;
    error = null;
    try {
      await beginBrainOAuth(target.id);
    } catch (err) {
      error = describeError(err);
    }
  }

  async function cancelSignIn() {
    if (!target) return;
    try {
      await cancelBrainOAuth(target.id);
    } catch (err) {
      error = describeError(err);
    }
  }

  async function signOut() {
    if (!target) return;
    error = null;
    try {
      await clearBrainCredential(target.id);
      target = { ...target, hasCredential: false };
      phase = null;
      onchanged();
    } catch (err) {
      error = describeError(err);
    }
  }

  const editing = $derived(target !== null);
  const validation = $derived(validateForm(draft));
  const isStdio = $derived(draft.transport === "stdio");
  const originChanged = $derived(editing && !isStdio && endpointChangesOrigin(original, draft.endpoint));
  const canSave = $derived(validation.ok && !busy && (!originChanged || confirmOrigin));
  const showCredentialInput = $derived(!editing || replacing || !target?.hasCredential);

  function pickPreset(id: string) {
    presetChoice = id;
    const p = presets.find((x) => x.id === id);
    draft = p ? draftFromPreset(p) : emptyDraft();
  }

  function setScope(scope: LocalScope, on: boolean) {
    const rest = draft.scopes.filter((s) => s !== scope);
    draft.scopes = on ? [...rest, scope] : rest;
  }

  async function submit(e: Event) {
    e.preventDefault();
    if (!canSave) return;
    busy = true;
    error = null;
    notice = null;
    let persisted = false;
    try {
      if (target) {
        // A local program's command (and its endpoint label) can never be edited; only these fields are sent.
        const patch = isStdio
          ? { name: draft.name.trim(), auth: draft.auth, scopes: [...draft.scopes] }
          : { name: draft.name.trim(), endpoint: draft.endpoint.trim(), auth: draft.auth, scopes: [...draft.scopes], allowPrivateNetwork: draft.allowPrivateNetwork };
        target = await updateBrain(target.id, patch);
      } else {
        target = await addBrain(draftToNewBrain(draft));
      }
      persisted = true;
      onchanged();
      if (credential !== "") {
        try {
          await setBrainCredential(target.id, credential);
        } finally {
          credential = "";
        }
        onchanged();
      }
      onclose();
    } catch (err) {
      error = describeError(err);
      if (persisted) notice = "The brain was saved, but the credential was not. Enter it again to retry.";
    } finally {
      // The secret never outlives the submit handler, success or failure.
      credential = "";
      replacing = false;
      busy = false;
    }
  }

  async function clearCredential() {
    if (!target) return;
    error = null;
    try {
      await clearBrainCredential(target.id);
      target = { ...target, hasCredential: false };
      onchanged();
    } catch (err) {
      error = describeError(err);
    }
  }
</script>

<form class="lattice-brain-form" data-testid="brain-form" onsubmit={submit} autocomplete="off">
  <h3>{editing ? "Edit brain" : "Add brain"}</h3>

  {#if !editing}
    <label>
      Start from
      <select data-testid="brain-form-preset" value={presetChoice} onchange={(e) => pickPreset(e.currentTarget.value)}>
        <option value="">Custom</option>
        {#each presets as p (p.id)}
          <option value={p.id}>{p.name}</option>
        {/each}
      </select>
    </label>
  {/if}

  <label>
    Name
    <input type="text" data-testid="brain-form-name" bind:value={draft.name} maxlength="80" />
  </label>
  {#if validation.errors.name}<p class="lattice-brain-err" data-testid="brain-form-err-name">{validation.errors.name}</p>{/if}

  {#if isStdio}
    {#if draft.stdioLocked}
      <p data-testid="brain-form-command-text">Program: <code>{original}</code></p>
      <p class="lattice-brain-hint" data-testid="brain-form-command-note">To change the program, remove and re-add this brain.</p>
    {:else}
      <label>
        Command (absolute path)
        <input type="text" data-testid="brain-form-command" bind:value={draft.command} spellcheck="false" placeholder="/usr/local/bin/my-mcp-server" />
      </label>
      {#if validation.errors.command}<p class="lattice-brain-err" data-testid="brain-form-err-command">{validation.errors.command}</p>{/if}
      <label>
        Arguments (one per line, at most 32)
        <textarea data-testid="brain-form-args" bind:value={draft.argsText} rows="3" spellcheck="false"></textarea>
      </label>
      {#if validation.errors.args}<p class="lattice-brain-err" data-testid="brain-form-err-args">{validation.errors.args}</p>{/if}
      {#if draft.auth === "bearer"}
        <label>
          Credential environment variable name
          <input type="text" data-testid="brain-form-envvar" bind:value={draft.envVar} spellcheck="false" placeholder="MY_BRAIN_TOKEN" />
        </label>
        {#if validation.errors.envVar}<p class="lattice-brain-err" data-testid="brain-form-err-envvar">{validation.errors.envVar}</p>{/if}
      {/if}
      <p class="lattice-brain-hint" data-testid="brain-form-confirm-note">Lattice will show a confirmation with the full command before saving.</p>
    {/if}
  {:else}
    <label>
      Server URL
      <input type="text" data-testid="brain-form-endpoint" bind:value={draft.endpoint} spellcheck="false" />
    </label>
    {#if validation.errors.endpoint}<p class="lattice-brain-err" data-testid="brain-form-err-endpoint">{validation.errors.endpoint}</p>{/if}
    {#if originChanged}
      <div class="lattice-brain-warn" role="alert" data-testid="brain-form-origin-warning">
        <p>Changing the server will delete this brain's saved credential and hold its queued writes.</p>
        <label><input type="checkbox" data-testid="brain-form-origin-confirm" bind:checked={confirmOrigin} /> I understand</label>
      </div>
    {/if}
  {/if}

  <label>
    Transport
    <select data-testid="brain-form-transport" bind:value={draft.transport} disabled={editing}>
      <option value="http">HTTP</option>
      <option value="stdio">Local program (stdio)</option>
    </select>
  </label>

  <label>
    Authentication
    <select data-testid="brain-form-auth" bind:value={draft.auth} disabled={draft.stdioLocked}>
      <option value="none">None</option>
      <option value="bearer">Bearer credential</option>
      {#if !isStdio}<option value="oauth">OAuth 2.1</option>{/if}
    </select>
  </label>

  <fieldset>
    <legend>Local scopes</legend>
    <label><input type="checkbox" data-testid="brain-form-scope-read" checked={draft.scopes.includes("read")} onchange={(e) => setScope("read", e.currentTarget.checked)} /> Read</label>
    <label><input type="checkbox" data-testid="brain-form-scope-write" checked={draft.scopes.includes("write")} onchange={(e) => setScope("write", e.currentTarget.checked)} /> Write</label>
    <p class="lattice-brain-hint">Local policy: without Write this app will never save to this brain.</p>
  </fieldset>
  {#if validation.errors.scopes}<p class="lattice-brain-err">{validation.errors.scopes}</p>{/if}

  {#if !isStdio}
    <label>
      <input type="checkbox" data-testid="brain-form-private" bind:checked={draft.allowPrivateNetwork} /> Allow private network
    </label>
    <p class="lattice-brain-hint">Only enable this for a server you run yourself. It lets this brain reach localhost and private addresses.</p>
  {/if}

  {#if draft.auth === "bearer"}
    {#if editing}
      <p data-testid="brain-form-cred-status">{target?.hasCredential ? "Credential saved" : "No credential"}</p>
      {#if target?.hasCredential}
        <button type="button" data-testid="brain-form-cred-replace" onclick={() => (replacing = true)}>Replace</button>
        <button type="button" data-testid="brain-form-cred-clear" onclick={() => void clearCredential()}>Clear</button>
      {/if}
    {/if}
    {#if showCredentialInput}
      <label>
        Credential (write-only)
        <input type="password" autocomplete="off" spellcheck="false" data-testid="brain-form-credential" bind:value={credential} />
      </label>
      <p class="lattice-brain-hint">Stored in your system keychain. It is never shown again.</p>
    {/if}
  {/if}

  {#if draft.auth === "oauth"}
    {#if !editing}
      <p class="lattice-brain-hint" data-testid="brain-form-oauth-note">Save the brain first, then edit it to sign in with your browser.</p>
    {:else}
      <p data-testid="brain-form-oauth-status">{target?.hasCredential ? "Signed in" : "Not signed in"}</p>
      {#if phase === "started" || phase === "waiting"}
        <button type="button" data-testid="brain-form-cancel-signin" onclick={() => void cancelSignIn()}>Cancel</button>
      {:else if target?.hasCredential}
        <button type="button" data-testid="brain-form-signout" onclick={() => void signOut()}>Sign out</button>
      {:else}
        <button type="button" data-testid="brain-form-signin" onclick={() => void signIn()}>Sign in</button>
      {/if}
      {#if phase}<p aria-live="polite" data-testid="brain-form-auth-phase">{authPhaseText(phase)}</p>{/if}
    {/if}
  {/if}

  {#if error}<p class="lattice-brain-err" role="alert" data-testid="brain-form-error">{error}</p>{/if}
  {#if notice}<p class="lattice-brain-hint">{notice}</p>{/if}

  <div class="lattice-brain-actions">
    <button type="submit" data-testid="brain-form-save" disabled={!canSave}>Save</button>
    <button type="button" data-testid="brain-form-cancel" onclick={onclose}>Cancel</button>
  </div>
</form>

<style>
  .lattice-brain-form {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .lattice-brain-form label {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .lattice-brain-form label:has(input[type="checkbox"]) {
    flex-direction: row;
    align-items: center;
    gap: 6px;
  }
  .lattice-brain-form fieldset {
    border: 1px solid transparent;
    padding: 0;
  }
  .lattice-brain-hint,
  .lattice-brain-err,
  .lattice-brain-warn p {
    margin: 0;
    font-size: 0.8em;
  }
  .lattice-brain-hint {
    opacity: 0.7;
  }
  .lattice-brain-err {
    color: #c33;
  }
  .lattice-brain-warn {
    border: 1px solid #c93;
    padding: 6px;
  }
  .lattice-brain-actions {
    display: flex;
    gap: 6px;
  }
  h3 {
    margin: 0;
  }
</style>
