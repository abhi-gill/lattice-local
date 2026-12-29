<script lang="ts">
  // AUTH-01..03: the Account / sign-in panel (opened via uiBus "openAuthSettings"; mounted in App.svelte so
  // it is reachable in the running app). Three ways to sign in:
  //  1. Built-in account (D-09): server URL + username + password -> auth_account_create / auth_account_login.
  //  2. A preset (D-10): pick Google/GitHub/Microsoft -> auth_oauth_begin (PKCE loopback).
  //  3. A custom OIDC issuer (AUTH-03): auth_provider_set then auth_oauth_begin.
  // Sign-in progress is shown as phase WORDS from the auth:phase stream. A token is NEVER rendered: tokens
  // live only in the OS keychain Rust-side (D-13); the password is a transient input, never stored.
  import { onDestroy, onMount } from "svelte";
  import { uiBus } from "../../app/ui-bus";
  import Modal from "../Modal.svelte";
  import type { IssuerConfig } from "../../ipc/auth";
  import { getAuthStore } from "./auth-store";
  import ProviderPresets from "./ProviderPresets.svelte";

  const store = getAuthStore();
  let open = $state(false);
  let rev = $state(0);
  const unsub = store.subscribe(() => rev++);

  // Built-in account form.
  let serverUrl = $state("");
  let username = $state("");
  let password = $state("");
  let mode = $state<"login" | "create">("login");

  // Which provider id we last started an OAuth sign-in for (to show its phase word).
  let signingProvider = $state<string | null>(null);

  onMount(() => {
    const ref = uiBus.on("openAuthSettings", () => void show());
    return () => uiBus.offref(ref);
  });
  onDestroy(unsub);

  async function show() {
    open = true;
    await store.load();
    await store.refresh();
  }

  function close() {
    open = false;
  }

  const view = $derived.by(() => {
    void rev;
    return {
      status: store.status,
      presets: store.presets,
      custom: store.customProviders,
      error: store.error,
      phaseWord: signingProvider ? store.phase[signingProvider] : undefined,
    };
  });

  const PHASE_TEXT: Record<string, string> = {
    started: "Opening your browser…",
    waiting: "Waiting for you to approve in the browser…",
    success: "Signed in",
    failed: "Sign-in failed",
    cancelled: "Sign-in cancelled",
  };

  async function submitAccount() {
    if (!serverUrl.trim() || !username.trim() || !password) return;
    if (mode === "create") await store.createAccount(serverUrl.trim(), username.trim(), password);
    else await store.login(serverUrl.trim(), username.trim(), password);
    // Drop the password from component state as soon as the call returns.
    password = "";
  }

  async function signInWithProvider(providerId: string) {
    signingProvider = providerId;
    await store.beginOAuth(providerId);
  }

  async function addIssuer(cfg: IssuerConfig) {
    const id = await store.addIssuer(cfg);
    // Immediately offer sign-in with the freshly added issuer.
    await signInWithProvider(id);
  }
</script>

{#if open}
  <Modal label="Account" onclose={close} class="lattice-signin">
    <div data-testid="auth-settings">
      <h2>Account</h2>

      {#if view.status?.signed_in}
        <div class="signed-in" data-testid="auth-signed-in">
          <p>
            Signed in{view.status.subject ? ` as ${view.status.subject}` : ""}
            <span class="kind" data-testid="auth-kind">({view.status.kind})</span>
          </p>
          <button type="button" data-testid="auth-signout" onclick={() => void store.logout()}>Sign out</button>
        </div>
      {:else}
        <section class="account" data-testid="account-form">
          <h3>Built-in account</h3>
          <div class="tabs">
            <button type="button" class:active={mode === "login"} data-testid="account-mode-login" onclick={() => (mode = "login")}>Log in</button>
            <button type="button" class:active={mode === "create"} data-testid="account-mode-create" onclick={() => (mode = "create")}>Create account</button>
          </div>
          <form
            onsubmit={(e) => {
              e.preventDefault();
              void submitAccount();
            }}
          >
            <label>
              Server URL
              <input type="text" bind:value={serverUrl} data-testid="account-server" placeholder="https://your-sync-server" />
            </label>
            <label>
              Username
              <input type="text" bind:value={username} data-testid="account-username" autocomplete="username" />
            </label>
            <label>
              Password
              <input type="password" bind:value={password} data-testid="account-password" autocomplete="current-password" />
            </label>
            <button type="submit" data-testid="account-submit">{mode === "create" ? "Create account" : "Log in"}</button>
          </form>
        </section>

        <ProviderPresets
          presets={view.presets}
          customProviders={view.custom}
          onsignin={(id) => void signInWithProvider(id)}
          onaddissuer={(cfg) => void addIssuer(cfg)}
          onremoveissuer={(id) => void store.removeIssuer(id)}
        />
      {/if}

      {#if view.phaseWord}
        <p class="phase" data-testid="auth-phase">{PHASE_TEXT[view.phaseWord] ?? view.phaseWord}</p>
        {#if view.phaseWord === "waiting" || view.phaseWord === "started"}
          <button type="button" data-testid="auth-cancel" onclick={() => void store.cancelOAuth()}>Cancel</button>
        {/if}
      {/if}

      {#if view.error}<p role="alert" data-testid="auth-error">{view.error}</p>{/if}
      <div class="row">
        <button type="button" data-testid="auth-settings-close" onclick={close}>Close</button>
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
    margin: 0 0 6px;
    font-size: 1em;
  }
  .account form,
  .signed-in {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 0.9em;
  }
  .tabs {
    display: flex;
    gap: 6px;
    margin-bottom: 6px;
  }
  .tabs .active {
    font-weight: bold;
    text-decoration: underline;
  }
  .phase {
    margin: 6px 0;
    color: var(--text-muted, #666);
  }
  .kind {
    color: var(--text-muted, #888);
  }
  .row {
    display: flex;
    gap: 6px;
    margin-top: 8px;
  }
  section.account {
    margin-bottom: 12px;
  }
</style>
