<script lang="ts">
  // One brain's control-center settings and its dashboard (LCC-30, option A1). The URL is an
  // ordinary setting. The password is typed here, goes to Rust and from there to the macOS
  // keychain; this page can set and remove it and is told only whether one is saved. The input is
  // emptied as soon as the call returns, success or failure, and its value is never kept anywhere
  // else. A brain with no control center URL shows its MCP view only (the other tabs), and says so.
  import { dashboardSettings, dashboardSource, type DashboardSettings, type DashboardStatus } from "../../../ipc/dashboard";
  import DashboardView from "./DashboardView.svelte";
  import { asDashboardError, describeError, REASON_TEXT } from "./dashboard-model";
  import type { DashboardSource } from "./dashboard-types";

  let {
    brainId,
    settings = dashboardSettings,
    source = dashboardSource,
    now,
  }: { brainId: string; settings?: DashboardSettings; source?: DashboardSource; now?: () => number } = $props();

  let status = $state<DashboardStatus | null>(null);
  let problem = $state<string | null>(null);
  let url = $state("");
  let secret = $state("");
  let busy = $state(false);
  /** Bumped when the URL or password changes, so the dashboard reads again. */
  let version = $state(0);

  const ready = $derived(!!status?.configured && !!status?.passwordSet && !status?.blocked);

  async function run(f: () => Promise<DashboardStatus>): Promise<void> {
    busy = true;
    problem = null;
    try {
      status = await f();
      version++;
    } catch (e) {
      problem = describeError(asDashboardError(e));
    } finally {
      secret = "";
      busy = false;
    }
  }

  async function load(): Promise<void> {
    try {
      status = await settings.status(brainId);
      url = status.url ?? "";
    } catch (e) {
      problem = describeError(asDashboardError(e));
    }
  }

  $effect(() => {
    void load();
  });
</script>

<div class="dp" data-testid="dashboard-panel">
  {#if problem}<p class="dp-error" role="alert" data-testid="dp-problem">{problem}</p>{/if}

  {#if status && !status.configured}
    <p class="dp-note" data-testid="dp-mcp-only">No control center is set for this brain. It shows its MCP view only (the tabs above).</p>
  {/if}

  <details class="dp-settings" open={!ready}>
    <summary class="dp-summary">
      <span class="dp-sum-title">Control center connection</span>
      {#if status?.configured && status.url}
        <span class="dp-sum-url">{status.url}</span>
      {/if}
      {#if status?.configured}
        <span class="dp-sum-chip" class:ok={status.signedIn}>
          {status.signedIn ? "signed in" : "not signed in"}
        </span>
      {/if}
    </summary>

    <div class="dp-settings-body">
      <form class="dp-form" onsubmit={(e) => { e.preventDefault(); void run(() => settings.urlSet(brainId, url.trim())); }}>
        <label for="dp-url-{brainId}">Control center URL</label>
        <input id="dp-url-{brainId}" data-testid="dp-url" type="url" inputmode="url" autocomplete="off" placeholder="https://control.example.com" bind:value={url} />
        <button type="submit" class="dp-btn" data-testid="dp-url-save" disabled={busy}>Save</button>
        {#if status?.configured}
          <button type="button" class="dp-btn" data-testid="dp-url-remove" disabled={busy} onclick={() => { url = ""; void run(() => settings.urlSet(brainId, "")); }}>Remove</button>
        {/if}
      </form>

      <form class="dp-form" onsubmit={(e) => { e.preventDefault(); void run(() => settings.passwordSet(brainId, secret)); }}>
        <label for="dp-pw-{brainId}">Control center password</label>
        <input id="dp-pw-{brainId}" data-testid="dp-password" type="password" autocomplete="off" spellcheck="false" placeholder={status?.passwordSet ? "saved: type to replace" : "type the owner password"} bind:value={secret} />
        <button type="submit" class="dp-btn" data-testid="dp-password-save" disabled={busy || secret.length === 0}>Save password</button>
        <button type="button" class="dp-btn" data-testid="dp-password-remove" disabled={busy || !status?.passwordSet} onclick={() => run(() => settings.passwordClear(brainId))}>Remove password</button>
      </form>

      {#if status}
        <ul class="dp-status" data-testid="dp-status">
          <li data-testid="dp-status-password">Password: {status.passwordSet ? "saved in the macOS keychain" : "not saved"}</li>
          {#if status.configured}
            <li data-testid="dp-status-session">Session: {status.signedIn ? "signed in (held in memory only)" : "not signed in"}</li>
          {/if}
          {#if status.blocked}
            <li class="dp-error" data-testid="dp-status-blocked">Logins stopped: {REASON_TEXT[status.blocked] ?? "unknown reason"}</li>
          {/if}
        </ul>
      {/if}
    </div>
  </details>

  {#if status?.configured && status.passwordSet}
    {#key version}
      <DashboardView {source} {brainId} {now} />
    {/key}
  {:else if status?.configured}
    <p class="dp-note" data-testid="dp-need-password">{REASON_TEXT.no_password}</p>
  {/if}
</div>

<style>
  .dp {
    display: flex;
    flex-direction: column;
    gap: 12px;
    color: var(--fg);
  }
  .dp-settings {
    background: var(--bg-side);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 8px 12px;
  }
  .dp-summary {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    cursor: pointer;
    font-size: 12.5px;
    color: var(--fg-dim);
  }
  .dp-sum-title {
    font-weight: 600;
    color: var(--fg);
  }
  .dp-sum-url {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--accent);
  }
  .dp-sum-chip {
    font-size: 11px;
    padding: 1px 7px;
    border-radius: 999px;
    border: 1px solid var(--border);
    color: var(--fg-dim);
  }
  .dp-sum-chip.ok {
    color: var(--ok);
    border-color: var(--ok);
  }
  .dp-settings-body {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-top: 10px;
    padding-top: 10px;
    border-top: 1px solid var(--border);
  }
  .dp-form {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .dp-form label {
    min-width: 12em;
    font-size: 12.5px;
    color: var(--fg-dim);
  }
  .dp-form input {
    flex: 1 1 14em;
    min-width: 0;
    background: var(--panel-elev);
    color: var(--fg);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 6px 9px;
    font: inherit;
    font-size: 12.5px;
  }
  .dp-btn {
    background: var(--panel-elev);
    color: var(--fg);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 5px 10px;
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .dp-btn:hover:not(:disabled) {
    border-color: var(--accent);
    color: var(--accent);
  }
  .dp-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .dp-status {
    list-style: none;
    margin: 0;
    padding: 0;
    font-size: 12px;
    color: var(--fg-dim);
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
  }
  .dp-note {
    margin: 0;
    font-size: 12.5px;
    color: var(--fg-dim);
  }
  .dp-error {
    margin: 0;
    font-size: 12.5px;
    color: var(--warn);
  }
</style>
