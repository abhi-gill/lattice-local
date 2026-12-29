<script lang="ts">
  // Honest consent surface for a grant widening (D-01, D-06, D-08). Every string here is rendered as
  // text (Svelte, no {@html}/innerHTML — L-09). This panel does NOT grant anything: it explains what
  // is being requested and hands off to the caller, which asks Rust (plugin_grants_set, confirmed=false)
  // so the NATIVE confirmation runs. The webview can never self-elevate.
  import { GRANT_META, type GrantResource } from "../permissions/grant-model";
  import type { PluginSummary } from "../../ipc/plugins";

  let {
    plugin,
    resources,
    onrequest,
    oncancel,
  }: {
    plugin: PluginSummary;
    /** The resources being requested in this widening. */
    resources: readonly GrantResource[];
    /** Proceed: the caller asks Rust, which runs the native confirmation. */
    onrequest: () => void;
    oncancel: () => void;
  } = $props();

  const items = $derived(resources.map((r) => GRANT_META[r]));
  const execGit = $derived(resources.includes("exec.git"));
</script>

<div class="lattice-grant-consent" role="dialog" aria-modal="true" data-testid="grant-consent">
  <h3>Grant permissions to {plugin.name}</h3>

  <p class="lattice-grant-honest" data-testid="grant-consent-honest">This plugin runs inside the app, with the same access as the app itself; grants limit what it is expected to do, not what hostile code could do.</p>
  <p class="lattice-grant-curated" data-testid="grant-consent-curated">
    The real protection is the curated, hash-pinned plugin set — only verified plugins can load. This
    prompt narrows what a well-behaved plugin reaches; it is not a sandbox around a malicious one.
  </p>

  <ul class="lattice-grant-resources" data-testid="grant-consent-resources">
    {#each items as meta (meta.resource)}
      <li>
        <strong>{meta.label}</strong>
        <span class="lattice-grant-expected">{meta.expected}</span>
      </li>
    {/each}
  </ul>

  {#if execGit}
    <p class="lattice-grant-execgit" role="alert" data-testid="grant-consent-execgit">
      Running git can run arbitrary code: a repository's own .git/config and hooks execute programs,
      so granting “Run git” trusts every repository this plugin operates on (D-08). Credential askpass
      is not supported — git uses your own credential helper or ssh-agent.
    </p>
  {/if}

  <p class="lattice-grant-note" data-testid="grant-consent-note">
    Lattice will ask you to confirm this in a native dialog; the app window cannot grant it by itself.
  </p>

  <div class="lattice-grant-actions">
    <button type="button" data-testid="grant-consent-request" onclick={onrequest}>Request permission</button>
    <button type="button" data-testid="grant-consent-cancel" onclick={oncancel}>Cancel</button>
  </div>
</div>

<style>
  .lattice-grant-consent {
    display: flex;
    flex-direction: column;
    gap: var(--size-4-2, 8px);
    border: 1px solid var(--background-modifier-border, var(--border));
    border-radius: var(--radius-m, 6px);
    padding: var(--size-4-3, 12px);
    background: var(--background-secondary, var(--bg-side));
    color: var(--text-normal, var(--fg));
  }
  .lattice-grant-consent h3 {
    margin: 0;
    font-size: var(--font-ui-larger, 16px);
  }
  .lattice-grant-honest {
    margin: 0;
    font-weight: 600;
  }
  .lattice-grant-curated,
  .lattice-grant-note {
    margin: 0;
    font-size: var(--font-ui-small, 12px);
    color: var(--text-muted, var(--fg-dim));
  }
  .lattice-grant-resources {
    margin: 0;
    padding-left: var(--size-4-3, 12px);
    display: flex;
    flex-direction: column;
    gap: var(--size-2-2, 4px);
  }
  .lattice-grant-expected {
    display: block;
    font-size: var(--font-ui-small, 12px);
    color: var(--text-muted, var(--fg-dim));
  }
  .lattice-grant-execgit {
    margin: 0;
    padding: var(--size-2-3, 6px);
    border: 1px solid var(--color-yellow, #c9a227);
    border-radius: var(--radius-s, 4px);
    font-size: var(--font-ui-small, 12px);
  }
  .lattice-grant-actions {
    display: flex;
    gap: var(--size-2-3, 6px);
  }
</style>
