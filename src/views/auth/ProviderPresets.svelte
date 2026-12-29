<script lang="ts">
  // AUTH-02 / AUTH-03 / D-10: OAuth-OIDC provider configuration.
  //  - Google / GitHub / Microsoft ship as EDITABLE presets with an EMPTY client_id by default (BYO public
  //    PKCE client — no client secret is ever shipped or entered). The issuer, client_id and scopes are all
  //    editable fields.
  //  - A custom-issuer form (AUTH-03) posts {issuer_url, client_id, scopes} via auth_provider_set to add any
  //    OIDC issuer by discovery. Added issuers are listed with their own "Sign in" + "Remove".
  // Everything here is secret-free config. Names/URLs are untrusted → text only (L-09).
  import type { AuthPresetSummary, AuthProviderSummary, IssuerConfig } from "../../ipc/auth";

  let {
    presets,
    customProviders,
    onsignin,
    onaddissuer,
    onremoveissuer,
  }: {
    presets: AuthPresetSummary[];
    customProviders: AuthProviderSummary[];
    onsignin: (providerId: string) => void;
    onaddissuer: (cfg: IssuerConfig) => void;
    onremoveissuer: (id: string) => void;
  } = $props();

  // Editable per-preset client_id / scopes (seeded empty per D-10). Only ever written on user input —
  // never mutated during render.
  let draft = $state<Record<string, { clientId: string; scopes: string }>>({});
  const clientIdOf = (p: AuthPresetSummary) => draft[p.id]?.clientId ?? p.client_id;
  const scopesOf = (p: AuthPresetSummary) => draft[p.id]?.scopes ?? p.scopes.join(", ");
  function setField(p: AuthPresetSummary, key: "clientId" | "scopes", val: string) {
    const cur = draft[p.id] ?? { clientId: p.client_id, scopes: p.scopes.join(", ") };
    draft[p.id] = { ...cur, [key]: val };
  }

  // Custom issuer form.
  let issuerUrl = $state("");
  let clientId = $state("");
  let scopes = $state("openid, email");
  let formError = $state<string | null>(null);

  function splitScopes(s: string): string[] {
    return s
      .split(",")
      .map((x) => x.trim())
      .filter((x) => x.length > 0);
  }

  function addIssuer() {
    formError = null;
    if (!issuerUrl.trim()) {
      formError = "Issuer URL is required.";
      return;
    }
    onaddissuer({ issuer_url: issuerUrl.trim(), client_id: clientId.trim(), scopes: splitScopes(scopes) });
    issuerUrl = "";
    clientId = "";
    scopes = "openid, email";
  }
</script>

<section class="lattice-presets" data-testid="provider-presets">
  <h3>OAuth / OIDC providers</h3>

  <ul data-testid="preset-list">
    {#each presets as p (p.id)}
      <li data-testid="preset-item" data-preset={p.id}>
        <strong data-testid="preset-name">{p.name}</strong>
        <span class="issuer" data-testid="preset-issuer">{p.issuer_url}</span>
        <label>
          Client ID (public, BYO)
          <input
            type="text"
            value={clientIdOf(p)}
            oninput={(e) => setField(p, "clientId", e.currentTarget.value)}
            data-testid="preset-client-id"
            placeholder="your OAuth client id"
          />
        </label>
        <label>
          Scopes
          <input type="text" value={scopesOf(p)} oninput={(e) => setField(p, "scopes", e.currentTarget.value)} data-testid="preset-scopes" />
        </label>
        <button type="button" data-testid="preset-signin" onclick={() => onsignin(p.id)}>Sign in with {p.name}</button>
      </li>
    {/each}
  </ul>

  <form
    class="issuer-form"
    data-testid="custom-issuer-form"
    onsubmit={(e) => {
      e.preventDefault();
      addIssuer();
    }}
  >
    <h4>Add a custom OIDC issuer</h4>
    <label>
      Issuer URL
      <input type="text" bind:value={issuerUrl} data-testid="issuer-url" placeholder="https://issuer.example.com" />
    </label>
    <label>
      Client ID
      <input type="text" bind:value={clientId} data-testid="issuer-client-id" placeholder="public PKCE client id" />
    </label>
    <label>
      Scopes
      <input type="text" bind:value={scopes} data-testid="issuer-scopes" />
    </label>
    {#if formError}<p role="alert" data-testid="issuer-error">{formError}</p>{/if}
    <button type="submit" data-testid="issuer-add">Add issuer</button>
  </form>

  {#if customProviders.length > 0}
    <ul data-testid="custom-provider-list">
      {#each customProviders as c (c.id)}
        <li data-testid="custom-provider-item">
          <span data-testid="custom-provider-issuer">{c.issuer_url}</span>
          <button type="button" data-testid="custom-provider-signin" onclick={() => onsignin(c.id)}>Sign in</button>
          <button type="button" data-testid="custom-provider-remove" onclick={() => onremoveissuer(c.id)}>Remove</button>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .lattice-presets ul {
    list-style: none;
    padding: 0;
    margin: 0 0 10px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .lattice-presets li {
    display: flex;
    flex-direction: column;
    gap: 4px;
    overflow-wrap: anywhere;
  }
  .issuer {
    color: var(--text-muted, #888);
    font-size: 0.85em;
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 0.9em;
  }
  .issuer-form {
    display: flex;
    flex-direction: column;
    gap: 6px;
    border-top: 1px solid var(--border, #ddd);
    padding-top: 8px;
  }
  h3 {
    margin: 0 0 6px;
    font-size: 1em;
  }
  h4 {
    margin: 0;
    font-size: 0.95em;
  }
</style>
