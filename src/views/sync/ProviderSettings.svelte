<script lang="ts">
  // The Sync settings panel (opened via uiBus "openSyncSettings"; mounted in App.svelte so it is reachable
  // in the running app). Composes the full status view, the provider picker + endpoint/remote config, the
  // conflict list, and the E2E / recovery-kit section. Honest limitation copy is always on screen:
  //  - D-11: the GIT provider syncs PLAINTEXT paths and content to the remote (standard git trust model).
  //  - D-12: the custom server v1 learns file count, sizes and timing (no padding/batching yet).
  // Nothing is hardcoded-endpoint-only (D-15): the user types the server URL / git remote. Credentials are
  // referenced by keychain id and never entered here (they live in the OS keychain, Rust-side, D-13).
  import { onDestroy, onMount } from "svelte";
  import { uiBus } from "../../app/ui-bus";
  import Modal from "../Modal.svelte";
  import type { SyncProviderConfig, SyncProviderKind } from "../../ipc/sync";
  import { getSyncStore } from "./sync-store";
  import SyncStatus from "./SyncStatus.svelte";
  import ConflictList from "./ConflictList.svelte";
  import RecoveryKit from "./RecoveryKit.svelte";

  let { onopenfile }: { onopenfile?: (path: string) => void } = $props();

  const store = getSyncStore();
  let open = $state(false);
  let rev = $state(0);
  const unsub = store.subscribe(() => rev++);

  // Provider form (blank by default — D-15, nothing hardcoded).
  let editingId = $state<string | null>(null);
  let name = $state("");
  let kind = $state<SyncProviderKind>("custom");
  let endpoint = $state("");
  let makeDefault = $state(false);
  let error = $state<string | null>(null);

  onMount(() => {
    const ref = uiBus.on("openSyncSettings", () => void show());
    return () => uiBus.offref(ref);
  });
  onDestroy(unsub);

  async function show() {
    open = true;
    resetForm();
    await store.load();
    await store.refresh();
  }

  function resetForm() {
    editingId = null;
    name = "";
    kind = "custom";
    endpoint = "";
    makeDefault = false;
    error = null;
  }

  const providers = $derived.by(() => {
    void rev;
    return store.providers;
  });

  function edit(id: string) {
    const p = store.providers.find((x) => x.id === id);
    if (!p) return;
    editingId = p.id;
    name = p.name;
    kind = p.kind;
    endpoint = p.endpoint ?? "";
    makeDefault = p.is_default;
  }

  async function save() {
    error = null;
    if (!name.trim() || !endpoint.trim()) {
      error = "Name and endpoint are required.";
      return;
    }
    const config: SyncProviderConfig = {
      id: editingId,
      name: name.trim(),
      kind,
      endpoint: endpoint.trim(),
      make_default: makeDefault,
    };
    try {
      await store.setProvider(config);
      resetForm();
    } catch (e) {
      error = String(e);
    }
  }

  async function remove(id: string) {
    try {
      await store.removeProvider(id);
      if (editingId === id) resetForm();
    } catch (e) {
      error = String(e);
    }
  }

  function openConflict(path: string) {
    onopenfile?.(path);
    open = false;
  }

  function close() {
    open = false;
  }

  const endpointLabel = $derived(kind === "git" ? "Git remote URL" : "Server URL");
</script>

{#if open}
  <Modal label="Sync settings" onclose={close} class="lattice-sync-settings">
    <div data-testid="sync-settings">
      <h2>Sync</h2>

      <SyncStatus />

      <section class="providers">
        <h3>Providers</h3>
        {#if providers.length === 0}
          <p data-testid="providers-empty">No sync provider configured yet.</p>
        {:else}
          <ul data-testid="providers-list">
            {#each providers as p (p.id)}
              <li data-testid="provider-item">
                <strong data-testid="provider-name">{p.name}</strong>
                <span data-testid="provider-kind">{p.kind === "git" ? "Git remote" : "Custom backend"}</span>
                <span data-testid="provider-endpoint">{p.endpoint ?? "(no endpoint)"}</span>
                {#if p.is_default}<span class="badge" data-testid="provider-default">Default</span>{/if}
                <span class="row">
                  <button type="button" data-testid="provider-edit" onclick={() => edit(p.id)}>Edit</button>
                  <button type="button" data-testid="provider-remove" onclick={() => void remove(p.id)}>Remove</button>
                </span>
              </li>
            {/each}
          </ul>
        {/if}

        <form
          class="provider-form"
          data-testid="provider-form"
          onsubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          <label>
            Name
            <input type="text" bind:value={name} data-testid="provider-input-name" placeholder="e.g. My server" />
          </label>
          <label>
            Provider type
            <select bind:value={kind} data-testid="provider-input-kind">
              <option value="custom">Custom backend (end-to-end encrypted)</option>
              <option value="git">Git remote (plaintext)</option>
            </select>
          </label>
          <label>
            {endpointLabel}
            <input type="text" bind:value={endpoint} data-testid="provider-input-endpoint" placeholder={kind === "git" ? "git@host:vault.git or https://…" : "https://…"} />
          </label>
          <p class="cred-note" data-testid="provider-cred-note">
            Credentials are stored in your OS keychain and referenced by id — never entered or shown here.
          </p>
          <label class="inline">
            <input type="checkbox" bind:checked={makeDefault} data-testid="provider-input-default" />
            Make this the default provider
          </label>
          <button type="submit" data-testid="provider-save">{editingId ? "Save provider" : "Add provider"}</button>
        </form>

        <!-- D-11 / D-12 honest limitation copy. Always visible so the privacy boundary is never hidden. -->
        <aside class="notices">
          <p data-testid="notice-git-plaintext">
            <strong>Git provider:</strong> syncs <em>plaintext</em> file paths and content to the remote — the
            standard git trust model. Anyone with access to the remote can read your notes and their names (D-11).
          </p>
          <p data-testid="notice-metadata-leak">
            <strong>Custom backend (v1):</strong> note content and paths are end-to-end encrypted, but the server
            still learns file count, sizes and sync timing. Full metadata hiding is not yet implemented (D-12).
          </p>
        </aside>
      </section>

      <ConflictList onopen={openConflict} />

      <RecoveryKit />

      {#if error}<p role="alert" data-testid="sync-settings-error">{error}</p>{/if}
      <div class="row">
        <button type="button" data-testid="sync-settings-close" onclick={close}>Close</button>
      </div>
    </div>
  </Modal>
{/if}

<style>
  h2 {
    margin: 0 0 8px;
    font-size: 1.1em;
  }
  h3 {
    margin: 12px 0 6px;
    font-size: 1em;
  }
  .providers ul {
    list-style: none;
    padding: 0;
    margin: 0 0 8px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .providers li {
    display: flex;
    flex-direction: column;
    gap: 2px;
    overflow-wrap: anywhere;
  }
  .provider-form {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-bottom: 10px;
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 0.9em;
  }
  label.inline {
    flex-direction: row;
    align-items: center;
    gap: 6px;
  }
  .cred-note,
  .notices p {
    font-size: 0.85em;
    color: var(--text-muted, #888);
    margin: 4px 0;
  }
  .notices {
    border-left: 3px solid #d6a13a;
    padding-left: 8px;
    margin: 8px 0;
  }
  .badge {
    font-size: 0.75em;
    background: var(--bg-muted, #eee);
    border-radius: 3px;
    padding: 0 4px;
    width: fit-content;
  }
  .row {
    display: flex;
    gap: 6px;
  }
</style>
