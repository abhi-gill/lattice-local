<script lang="ts">
  // Settings > Plugins panel (PLGN-06). Lists the curated, hash-pinned set and drives the plugin_*
  // brokers through src/ipc (no @tauri-apps import — ESLint zone, D-04/D-07). Every plugin string is
  // rendered as text (Svelte, no {@html} — L-09).
  //
  // The grant invariant (T-05-18-1): the UI reflects Rust-persisted state ONLY. A toggle is never
  // optimistic — after every plugin_grants_set we store ONLY what Rust returned, and the checkbox is
  // reverted to the authoritative value the instant it is clicked. A widening opens the honest
  // GrantConsent, and the actual elevation is native-confirmed in Rust (D-06); the webview always
  // calls with confirmed=false and so can never self-elevate.
  import { onMount } from "svelte";
  import {
    activatePlugin,
    deactivatePlugin,
    getPluginGrants,
    installPlugin,
    listPlugins,
    setPluginGrants,
    type Grants,
    type PluginSummary,
  } from "../../ipc/plugins";
  import { curatedById } from "../manifest/curated";
  import { GRANT_META, GRANT_RESOURCES, grantedResources, isAllowed, isWidening, withGrant, type GrantResource } from "../permissions/grant-model";
  import GrantConsent from "./GrantConsent.svelte";

  let plugins = $state<PluginSummary[]>([]);
  let grants = $state<Record<string, Grants>>({});
  let error = $state<string | null>(null);
  let busy = $state(false);
  let pending = $state<{ id: string; resource: GrantResource } | null>(null);

  function describe(err: unknown): string {
    if (typeof err === "string") return err;
    if (err instanceof Error) return err.message;
    return "Something went wrong.";
  }

  async function refresh() {
    error = null;
    try {
      const list = await listPlugins();
      const next: Record<string, Grants> = {};
      for (const p of list) {
        if (p.active) next[p.id] = await getPluginGrants(p.id);
      }
      plugins = list;
      grants = next;
    } catch (err) {
      error = describe(err);
    }
  }

  onMount(refresh);

  async function run(fn: () => Promise<unknown>) {
    busy = true;
    error = null;
    try {
      await fn();
      await refresh();
    } catch (err) {
      error = describe(err);
    } finally {
      busy = false;
    }
  }

  function grantsFor(id: string): Grants {
    return grants[id] ?? { allow: [], deny: [] };
  }

  // The ONLY path that persists grants. Rust owns the native confirmation of a widening (confirmed is
  // always false from the webview); we store ONLY the authoritative table Rust returns.
  async function applyGrants(id: string, next: Grants) {
    busy = true;
    error = null;
    try {
      const confirmed = await setPluginGrants(id, next, false);
      grants = { ...grants, [id]: confirmed };
    } catch (err) {
      error = describe(err);
    } finally {
      busy = false;
    }
  }

  function onToggle(p: PluginSummary, resource: GrantResource, el: HTMLInputElement) {
    const desired = el.checked;
    const before = grantsFor(p.id);
    // Revert the DOM to the authoritative value immediately; the checkbox only changes once Rust
    // confirms. (A refused widening therefore never appears enabled — T-05-18-1.)
    el.checked = isAllowed(before, resource);
    const after = withGrant(before, resource, desired);
    if (desired && isWidening(before, after)) {
      pending = { id: p.id, resource }; // show honest consent before asking Rust (D-01/D-06)
      return;
    }
    void applyGrants(p.id, after); // narrowing / revoke: no native confirmation needed
  }

  function confirmPending() {
    if (!pending) return;
    const { id, resource } = pending;
    pending = null;
    void applyGrants(id, withGrant(grantsFor(id), resource, true));
  }
  function cancelPending() {
    pending = null;
  }
</script>

<section class="lattice-plugins-settings" data-testid="plugins-settings">
  <h2>Community plugins</h2>
  <p class="lattice-plugins-intro">
    Lattice runs a small, curated set of plugins pinned to an exact version and hash (D-12). Only these
    verified plugins can load — this is the real protection. A plugin runs inside the app; the
    permission toggles below limit what it is expected to do, not what hostile code could do.
  </p>
  {#if error}<p class="lattice-plugins-err" role="alert" data-testid="plugins-error">{error}</p>{/if}

  <ul class="lattice-plugins-list">
    {#each plugins as p (p.id)}
      {@const curated = curatedById(p.id)}
      <li class="lattice-plugin" data-testid="plugin-row" data-plugin={p.id}>
        <div class="lattice-plugin-head">
          <span class="lattice-plugin-name" data-testid="plugin-name">{p.name}</span>
          <span class="lattice-plugin-version" data-testid="plugin-version">v{p.version}</span>
          <span class="lattice-plugin-compat" data-testid="plugin-compat" data-compat={p.compat}>{p.compat}</span>
        </div>

        {#if curated}
          <p class="lattice-plugin-hash" data-testid="plugin-hash" title={curated.sha256}>pinned sha256 {curated.sha256.slice(0, 12)}…</p>
          {#if p.compat !== "works"}
            <p class="lattice-plugin-note" data-testid="plugin-note">{curated.note}</p>
          {/if}
        {/if}

        <div class="lattice-plugin-actions">
          {#if !p.installed}
            <button type="button" data-testid="plugin-install" disabled={busy} onclick={() => run(() => installPlugin(p.id))}>Install</button>
          {:else if !p.active}
            <button type="button" data-testid="plugin-activate" disabled={busy} onclick={() => run(() => activatePlugin(p.id))}>Activate</button>
          {:else}
            <button type="button" data-testid="plugin-deactivate" disabled={busy} onclick={() => run(() => deactivatePlugin(p.id))}>Deactivate</button>
          {/if}
        </div>

        {#if p.active}
          <fieldset class="lattice-plugin-grants" data-testid="plugin-grants">
            <legend>Permissions</legend>
            {#each GRANT_RESOURCES as resource (resource)}
              {@const on = isAllowed(grantsFor(p.id), resource)}
              <label class="lattice-grant-toggle">
                <input
                  type="checkbox"
                  data-testid={`plugin-grant-${p.id}-${resource}`}
                  checked={on}
                  disabled={busy}
                  onchange={(e) => onToggle(p, resource, e.currentTarget)}
                />
                {GRANT_META[resource].label}
              </label>
            {/each}
            <p class="lattice-plugin-granted" data-testid="plugin-granted">
              Granted: {grantedResources(grantsFor(p.id))
                .map((r) => GRANT_META[r].label)
                .join(", ") || "none"}
            </p>
          </fieldset>
        {/if}
      </li>
    {/each}
  </ul>

  {#if pending}
    {@const req = pending}
    {@const cp = plugins.find((p) => p.id === req.id)}
    {#if cp}
      <GrantConsent plugin={cp} resources={[req.resource]} onrequest={confirmPending} oncancel={cancelPending} />
    {/if}
  {/if}
</section>

<style>
  .lattice-plugins-settings {
    display: flex;
    flex-direction: column;
    gap: var(--size-4-2, 8px);
    color: var(--text-normal, var(--fg));
  }
  .lattice-plugins-settings h2 {
    margin: 0;
    font-size: var(--font-ui-larger, 16px);
  }
  .lattice-plugins-intro {
    margin: 0;
    font-size: var(--font-ui-small, 12px);
    color: var(--text-muted, var(--fg-dim));
  }
  .lattice-plugins-err {
    margin: 0;
    color: var(--text-error, var(--danger));
    font-size: var(--font-ui-small, 12px);
  }
  .lattice-plugins-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--size-4-2, 8px);
  }
  .lattice-plugin {
    display: flex;
    flex-direction: column;
    gap: var(--size-2-2, 4px);
    border: 1px solid var(--background-modifier-border, var(--border));
    border-radius: var(--radius-m, 6px);
    padding: var(--size-4-2, 8px);
  }
  .lattice-plugin-head {
    display: flex;
    align-items: baseline;
    gap: var(--size-2-3, 6px);
  }
  .lattice-plugin-name {
    font-weight: 600;
  }
  .lattice-plugin-version {
    font-size: var(--font-ui-small, 12px);
    color: var(--text-muted, var(--fg-dim));
  }
  .lattice-plugin-compat {
    margin-left: auto;
    font-size: var(--font-ui-smaller, 11px);
    text-transform: uppercase;
    letter-spacing: 0.04em;
    padding: 0 var(--size-2-2, 4px);
    border-radius: var(--radius-s, 4px);
    border: 1px solid var(--background-modifier-border, var(--border));
  }
  .lattice-plugin-compat[data-compat="works"] {
    color: var(--color-green, #3a9b57);
  }
  .lattice-plugin-compat[data-compat="partial"] {
    color: var(--color-yellow, #c9a227);
  }
  .lattice-plugin-compat[data-compat="unsupported"] {
    color: var(--color-red, #d33);
  }
  .lattice-plugin-hash {
    margin: 0;
    font-family: var(--font-monospace);
    font-size: var(--font-ui-smaller, 11px);
    color: var(--text-faint, var(--fg-dim));
  }
  .lattice-plugin-note {
    margin: 0;
    font-size: var(--font-ui-small, 12px);
    color: var(--text-muted, var(--fg-dim));
  }
  .lattice-plugin-grants {
    border: 1px solid transparent;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--size-2-1, 2px);
  }
  .lattice-grant-toggle {
    display: flex;
    align-items: center;
    gap: var(--size-2-3, 6px);
    font-size: var(--font-ui-small, 12px);
  }
  .lattice-plugin-granted {
    margin: var(--size-2-2, 4px) 0 0;
    font-size: var(--font-ui-smaller, 11px);
    color: var(--text-muted, var(--fg-dim));
  }
</style>
