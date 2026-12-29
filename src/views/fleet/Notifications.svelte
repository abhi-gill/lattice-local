<script lang="ts">
  // Notifications (LCC-17): one ntfy server and its write-only credential, one row per channel (enabled, topic, send a
  // test) and, on a Mac, the ntfy-macos notifier (status line and the button that writes its config file).
  // Validation is Rust's: a rejected save shows Rust's message inline. The credential field is write-only: it is sent to
  // the keychain through `setSecret` and cleared at once; the panel only ever learns whether one is set. It talks only to the
  // `notifications_*` and `notifier_*` commands (Notifications.ipc.test.ts checks every command name it sends).
  import { onMount } from "svelte";
  import {
    notificationsChannelSet,
    notificationsGet,
    notificationsServerSet,
    notificationsTest,
    notificationsSimulateBlocked,
    notifierConfigWrite,
    notifierStatus,
    NTFY_CREDENTIAL_KIND,
    type ChannelId,
    type NotificationsSimulateStep,
    type NotificationsView,
    type NotifierStatus,
  } from "../../ipc/notifications";
  import { deleteSecret, setSecret } from "../../ipc/secrets";

  let { onClose = null }: { onClose?: (() => void) | null } = $props();

  type Msg = { ok: boolean; text: string };
  type Draft = { enabled: boolean; topic: string };

  const LABEL: Record<ChannelId, { name: string; use: string }> = {
    attention: { name: "Attention", use: "a blocked agent, a failed job, a missed dead-man switch" },
    review: { name: "Review", use: "work waiting on your decision or sign-off" },
    status: { name: "Status", use: "cleared alerts and routine successes" },
    infra: { name: "Infra", use: "the VPS, backups, cron" },
  };

  let view = $state<NotificationsView | null>(null);
  let server = $state("");
  let allowPrivateNetwork = $state(false);
  let credential = $state("");
  let drafts = $state<Record<string, Draft>>({});
  let notifier = $state<NotifierStatus | null>(null);

  let loadError = $state<string | null>(null);
  let serverError = $state<string | null>(null);
  let serverSaved = $state(false);
  let credMsg = $state<Msg | null>(null);
  let credRefreshErr = $state<string | null>(null);
  let channelErr = $state<Record<string, string | null>>({});
  let channelSaved = $state<Record<string, boolean>>({});
  let testMsg = $state<Record<string, Msg | null>>({});
  let simulate = $state<NotificationsSimulateStep[] | null>(null);
  let simulateErr = $state<string | null>(null);
  let writeMsg = $state<Msg | null>(null);
  let writeNeedsStart = $state(false);
  let busy = $state(false);

  const errText = (e: unknown): string => (typeof e === "string" ? e : e instanceof Error ? e.message : "failed");

  /** Take the saved state. `keepDrafts` keeps unsaved channel edits (a server or credential change must not drop them). */
  function fill(v: NotificationsView, keepDrafts = false): void {
    view = v;
    server = v.server;
    allowPrivateNetwork = v.allowPrivateNetwork;
    if (keepDrafts) {
      const next: Record<string, Draft> = {};
      for (const c of v.channels) next[c.id] = drafts[c.id] ?? { enabled: c.enabled, topic: c.topic };
      drafts = next;
    } else {
      drafts = Object.fromEntries(v.channels.map((c) => [c.id, { enabled: c.enabled, topic: c.topic }]));
    }
  }

  onMount(async () => {
    try {
      fill(await notificationsGet());
    } catch (e) {
      loadError = errText(e);
      return;
    }
    try {
      notifier = await notifierStatus();
    } catch {
      notifier = null; // the status line is optional; the rest of the panel works without it
    }
  });

  async function saveServer(): Promise<void> {
    busy = true;
    serverError = null;
    serverSaved = false;
    try {
      fill(await notificationsServerSet({ server: server.trim(), allowPrivateNetwork }), true);
      serverSaved = true;
    } catch (e) {
      serverError = errText(e);
    } finally {
      busy = false;
    }
  }

  /** After the keychain call succeeded: re-read the saved state. A failed re-read is reported apart from the stored result. */
  async function refreshAfterCredential(): Promise<void> {
    try {
      fill(await notificationsGet(), true);
    } catch (e) {
      credRefreshErr = `Could not refresh the settings: ${errText(e)}`;
    }
  }

  async function setCredential(): Promise<void> {
    const host = view?.credentialHost;
    if (!host || !credential || busy) return;
    const value = credential;
    credential = ""; // gone from the field before the call returns, whatever the outcome
    credMsg = null;
    credRefreshErr = null;
    busy = true;
    try {
      await setSecret(NTFY_CREDENTIAL_KIND, host, value);
      credMsg = { ok: true, text: "Credential stored in the keychain." };
      await refreshAfterCredential();
    } catch (e) {
      credMsg = { ok: false, text: errText(e) };
    } finally {
      busy = false;
    }
  }

  async function clearCredential(): Promise<void> {
    const host = view?.credentialHost;
    if (!host || busy) return;
    credMsg = null;
    credRefreshErr = null;
    busy = true;
    try {
      await deleteSecret(NTFY_CREDENTIAL_KIND, host);
      credMsg = { ok: true, text: "Credential removed." };
      await refreshAfterCredential();
    } catch (e) {
      credMsg = { ok: false, text: errText(e) };
    } finally {
      busy = false;
    }
  }

  async function saveChannel(id: ChannelId): Promise<void> {
    const d = drafts[id];
    if (!d) return;
    busy = true;
    channelErr[id] = null;
    channelSaved[id] = false;
    try {
      const v = await notificationsChannelSet({ id, enabled: d.enabled, topic: d.topic.trim() });
      const keep = { ...drafts };
      fill(v, true);
      // The saved channel takes the saved values; the other rows keep their unsaved edits.
      const c = v.channels.find((x) => x.id === id);
      if (c) keep[id] = { enabled: c.enabled, topic: c.topic };
      drafts = keep;
      channelSaved[id] = true;
    } catch (e) {
      channelErr[id] = errText(e);
    } finally {
      busy = false;
    }
  }

  async function sendTest(id: ChannelId): Promise<void> {
    busy = true;
    testMsg[id] = null;
    try {
      const r = await notificationsTest(id);
      testMsg[id] = { ok: r.ok, text: r.message };
    } catch (e) {
      testMsg[id] = { ok: false, text: errText(e) };
    } finally {
      busy = false;
    }
  }

  /** The simulated blocked-then-cleared pair, through the real sender. One result line per step, in order. */
  async function simulateBlocked(): Promise<void> {
    busy = true;
    simulate = null;
    simulateErr = null;
    try {
      simulate = await notificationsSimulateBlocked();
    } catch (e) {
      simulateErr = errText(e);
    } finally {
      busy = false;
    }
  }

  const simulateLine = (s: NotificationsSimulateStep): string =>
    `${s.channel === "attention" ? "Blocked" : "Cleared"} on ${LABEL[s.channel].name}: ${s.message}`;

  async function writeNotifier(): Promise<void> {
    busy = true;
    writeMsg = null;
    writeNeedsStart = false;
    try {
      const r = await notifierConfigWrite();
      notifier = r.status;
      // The installer starts the notifier at login only once a config exists, so a Mac that has none yet needs a second run.
      writeNeedsStart = !r.status.running;
      writeMsg = {
        ok: true,
        text: r.backedUp ? `Wrote ${r.configPath}. The previous file was kept as config.yml.bak.` : `Wrote ${r.configPath}.`,
      };
    } catch (e) {
      writeMsg = { ok: false, text: errText(e) };
    } finally {
      busy = false;
    }
  }

  const notifierLine = (n: NotifierStatus): string =>
    [
      n.appInstalled ? "ntfy-macos is installed" : "ntfy-macos is not installed",
      n.running ? "running" : "not running",
      n.configExists ? "config written" : "no config yet",
      ...(n.backupExists ? ["one backup kept"] : []),
    ].join(" · ");
</script>

<section class="al" aria-label="Notification settings" data-testid="alert-settings">
  <header class="al-head">
    <h3 class="al-title">Notifications</h3>
    <span class="al-state" data-testid="alert-active">{view?.active ? "sending" : "off"}</span>
    <span class="al-spacer"></span>
    {#if onClose}<button class="al-btn" onclick={onClose} aria-label="Close notification settings" data-testid="alert-close">✕</button>{/if}
  </header>

  {#if loadError}
    <p class="al-err" data-testid="alert-load-error">Could not read the notification settings: {loadError}</p>
  {:else if !view}
    <p class="al-note">Reading…</p>
  {:else}
    <p class="al-note">
      One ntfy server, four channels, each one topic. On a public ntfy server a topic is the only protection unless you also
      set an access credential: pick hard-to-guess topic names.
    </p>

    <fieldset class="al-box">
      <legend>Server</legend>
      <label class="al-field">Server
        <input type="text" bind:value={server} placeholder="https://ntfy.example.org" autocomplete="off" spellcheck="false" data-testid="alert-server" />
      </label>
      <label class="al-check"><input type="checkbox" bind:checked={allowPrivateNetwork} data-testid="alert-private" /> Allow a private or loopback address (self-hosted server)</label>
      <div class="al-actions">
        <button class="al-btn" onclick={() => void saveServer()} disabled={busy} data-testid="alert-save">Save server</button>
      </div>
      {#if serverError}<p class="al-err" role="alert" data-testid="alert-save-error">{serverError}</p>{/if}
      {#if serverSaved && !serverError}<p class="al-ok" data-testid="alert-saved">Saved.</p>{/if}
    </fieldset>

    <fieldset class="al-box al-cred">
      <legend>Access credential (optional, write-only)</legend>
      {#if !view.credentialHost}
        <p class="al-note">Save a valid server first: the credential is stored per server.</p>
      {:else}
        <p class="al-note">
          For <code>{view.credentialHost}</code>:
          <strong data-testid="alert-cred-state">{view.credentialSet ? "set" : "not set"}</strong>. It is kept in the OS keychain and never shown.
        </p>
        <div class="al-actions">
          <input type="password" bind:value={credential} placeholder="paste the credential" autocomplete="new-password" spellcheck="false" data-testid="alert-cred-input" aria-label="Access credential" />
          <button class="al-btn" onclick={() => void setCredential()} disabled={!credential || busy} data-testid="alert-cred-set">{view.credentialSet ? "Replace" : "Set"}</button>
          <button class="al-btn" onclick={() => void clearCredential()} disabled={!view.credentialSet || busy} data-testid="alert-cred-clear">Clear</button>
        </div>
      {/if}
      {#if credMsg}<p class={credMsg.ok ? "al-ok" : "al-err"} data-testid="alert-cred-msg">{credMsg.text}</p>{/if}
      {#if credRefreshErr}<p class="al-err" role="alert" data-testid="alert-cred-refresh-error">{credRefreshErr}</p>{/if}
    </fieldset>

    <fieldset class="al-box">
      <legend>Channels</legend>
      {#each view.channels as c (c.id)}
        {@const d = drafts[c.id] ?? { enabled: c.enabled, topic: c.topic }}
        <div class="al-chan" data-testid={`notif-channel-${c.id}`}>
          <div class="al-chan-head">
            <label class="al-check">
              <input type="checkbox" checked={d.enabled} onchange={(e) => (drafts[c.id] = { ...d, enabled: e.currentTarget.checked })} data-testid={`notif-channel-${c.id}-enabled`} />
              <strong>{LABEL[c.id].name}</strong>
            </label>
            <span class="al-note">{LABEL[c.id].use} · default priority {c.defaultPriority}{c.id === "infra" ? " (4 on failure)" : ""}</span>
          </div>
          <div class="al-actions">
            <input type="text" class="al-topic" value={d.topic} oninput={(e) => (drafts[c.id] = { ...d, topic: e.currentTarget.value })} placeholder={c.defaultTopic} autocomplete="off" spellcheck="false" aria-label={`${LABEL[c.id].name} topic`} data-testid={`notif-channel-${c.id}-topic`} />
            <button class="al-btn" onclick={() => void saveChannel(c.id)} disabled={busy} data-testid={`notif-channel-${c.id}-save`}>Save</button>
            <button class="al-btn" onclick={() => void sendTest(c.id)} disabled={busy || !view.credentialHost} title="Uses the saved settings" data-testid={`notif-channel-${c.id}-test`}>Send test</button>
          </div>
          {#if channelErr[c.id]}<p class="al-err" role="alert" data-testid={`notif-channel-${c.id}-error`}>{channelErr[c.id]}</p>{/if}
          {#if channelSaved[c.id] && !channelErr[c.id]}<p class="al-ok" data-testid={`notif-channel-${c.id}-saved`}>Saved.</p>{/if}
          {#if testMsg[c.id]}<p class={testMsg[c.id]!.ok ? "al-ok" : "al-err"} data-testid={`notif-channel-${c.id}-test-result`}>{testMsg[c.id]!.text}</p>{/if}
        </div>
      {/each}
      <div class="al-actions">
        <button class="al-btn" onclick={() => void simulateBlocked()} disabled={busy || !view.credentialHost} title="Sends a blocked and then a cleared alert through the saved settings" data-testid="notif-simulate">Simulate blocked agent</button>
      </div>
      {#if simulateErr}<p class="al-err" role="alert" data-testid="notif-simulate-error">{simulateErr}</p>{/if}
      {#if simulate}
        {#each simulate as s (s.channel)}
          <p class={s.ok ? "al-ok" : "al-note"} data-testid={`notif-simulate-${s.channel}`}>{simulateLine(s)}</p>
        {/each}
      {/if}
    </fieldset>

    {#if notifier?.supported}
      <fieldset class="al-box">
        <legend>Mac notifier (ntfy-macos)</legend>
        <p class="al-note" data-testid="notif-notifier-status">{notifierLine(notifier)}</p>
        {#if notifier.appInstalled && notifier.credentialPresent === false && view.server}
          <p class="al-err" role="alert" data-testid="notif-no-token">
            ntfy-macos has no token for <code>{view.server}</code>, so it connects without credentials. Add it once, in your
            terminal, so the token stays out of shell history. Use exactly this server string, since the keychain entry is keyed
            by it: <code>read -rs T && ntfy-macos auth add {view.server} "$T"; unset T</code>. Then type or paste the token and
            press Return (nothing is shown). Lattice never reads it.
          </p>
        {/if}
        <p class="al-note">
          Lattice writes the whole config file from the server and channels above, keeping one backup of the previous file; hand edits are
          not kept. No credential is written to it: add yours once with <code>ntfy-macos auth add</code>.
        </p>
        <div class="al-actions">
          <button class="al-btn" onclick={() => void writeNotifier()} disabled={busy || !view.credentialHost} title={view.credentialHost ? "Writes the saved settings" : "Save a valid server first"} data-testid="notif-write-notifier">Write Mac notifier config</button>
        </div>
        {#if writeMsg}<p class={writeMsg.ok ? "al-ok" : "al-err"} data-testid="notif-write-result">{writeMsg.text}</p>{/if}
        {#if writeMsg?.ok && writeNeedsStart}<p class="al-note" data-testid="notif-write-next">The notifier is not running yet. Run <code>scripts/install-ntfy-macos.sh</code> again to start it now and at every login.</p>{/if}
      </fieldset>
    {/if}
  {/if}
</section>

<style>
  .al {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 12px;
    padding: 12px 14px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--bg-side);
    color: var(--fg);
    max-width: 640px;
  }
  .al-head {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }
  .al-title {
    margin: 0;
    font-size: 1em;
    font-weight: 650;
  }
  .al-state {
    font-size: 0.75em;
    color: var(--fg-dim);
  }
  .al-spacer {
    flex: 1;
  }
  .al-note {
    margin: 0;
    font-size: 0.8em;
    color: var(--fg-dim);
  }
  .al-field {
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-size: 0.8em;
    color: var(--fg-dim);
  }
  .al-field input,
  .al-cred input {
    font: inherit;
    padding: 4px 8px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    color: var(--fg);
  }
  .al-check {
    font-size: 0.85em;
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .al-actions {
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
  }
  .al-btn {
    font: inherit;
    font-size: 0.8em;
    padding: 2px 10px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    color: var(--fg);
    cursor: pointer;
  }
  .al-btn:hover:not(:disabled) {
    border-color: var(--accent);
  }
  .al-btn:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .al-box {
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 8px 10px;
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .al-box legend {
    font-size: 0.8em;
    color: var(--fg-dim);
    padding: 0 4px;
  }
  .al-chan {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding-bottom: 6px;
    border-bottom: 1px solid var(--border);
  }
  .al-chan:last-child {
    border-bottom: none;
    padding-bottom: 0;
  }
  .al-chan-head {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 10px;
    align-items: baseline;
  }
  .al-topic {
    flex: 1;
    min-width: 12em;
    font: inherit;
    padding: 4px 8px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    color: var(--fg);
  }
  .al-err {
    margin: 0;
    font-size: 0.8em;
    color: var(--danger);
  }
  .al-ok {
    margin: 0;
    font-size: 0.8em;
    color: var(--ok);
  }
</style>
