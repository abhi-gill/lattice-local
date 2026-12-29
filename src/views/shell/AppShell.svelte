<script lang="ts">
  // The app's primary surface: a shared header (eye logo, name, Fleets | Inbox | Brains switch, version) over
  // the local-first control centers. All views stay mounted so switching keeps their state (open panels,
  // selected brain); the eye spins while any view is loading something the user asked for.
  import { onMount } from "svelte";
  import eyeAnim from "../../assets/eye.webp";
  import eyeStill from "../../assets/eye-still.png";
  import { appInfo } from "../../ipc/app";
  import FleetBoard from "../fleet/FleetBoard.svelte";
  import InboxView from "../inbox/InboxView.svelte";
  import BrainsView from "../brains/BrainsView.svelte";
  import { uiBusy } from "./ui-busy.svelte";

  type Tab = "fleets" | "inbox" | "brains";
  const TAB_KEY = "lattice:tab";

  function loadTab(): Tab {
    try {
      const saved = localStorage.getItem(TAB_KEY);
      return saved === "inbox" || saved === "brains" ? saved : "fleets";
    } catch {
      return "fleets";
    }
  }

  let tab = $state<Tab>(loadTab());
  let version = $state("");

  /** Endpoint the Brains view should select (set when jumping from a fleet's brain). */
  let brainFocus = $state<{ endpoint: string; seq: number } | null>(null);
  /** Herd slug & optional inbox ID the Herd Inbox view should focus (set when jumping from a local herd card). */
  let inboxFocus = $state<{ herd: string; inboxId?: string | null; seq: number } | null>(null);

  function show(t: Tab): void {
    tab = t;
    try {
      localStorage.setItem(TAB_KEY, t);
    } catch {
      // ignore — storage unavailable
    }
  }

  function openBrain(endpoint: string): void {
    brainFocus = { endpoint, seq: (brainFocus?.seq ?? 0) + 1 };
    show("brains");
  }

  function openInbox(herd: string, inboxId?: string | null): void {
    inboxFocus = { herd, inboxId: inboxId ?? null, seq: (inboxFocus?.seq ?? 0) + 1 };
    show("inbox");
  }

  onMount(() => {
    appInfo()
      .then((i) => {
        version = i.version;
      })
      .catch(() => undefined);
  });

  const busy = $derived(uiBusy.any);
</script>

<div class="shell">
  <header class="shell-head">
    <picture class="shell-logo" data-testid="app-logo">
      <source srcset={eyeStill} media="(prefers-reduced-motion: reduce)" />
      <img src={busy ? eyeAnim : eyeStill} alt="" width="22" height="22" data-busy={busy} />
    </picture>
    <h1 class="shell-title">Lattice</h1>
    <nav class="shell-tabs" aria-label="Control centers">
      <button type="button" class:active={tab === "fleets"} aria-current={tab === "fleets" ? "page" : undefined} onclick={() => show("fleets")} data-testid="nav-fleets">Fleets</button>
      <button type="button" class:active={tab === "inbox"} aria-current={tab === "inbox" ? "page" : undefined} onclick={() => show("inbox")} data-testid="nav-inbox">Inbox</button>
      <button type="button" class:active={tab === "brains"} aria-current={tab === "brains" ? "page" : undefined} onclick={() => show("brains")} data-testid="nav-brains">Brains</button>
    </nav>
    <span class="shell-spacer"></span>
    {#if version}<span class="shell-version">v{version}</span>{/if}
  </header>

  <div class="shell-body" hidden={tab !== "fleets"}>
    <FleetBoard onOpenBrain={openBrain} onOpenInbox={openInbox} />
  </div>
  <div class="shell-body" hidden={tab !== "inbox"}>
    <InboxView active={tab === "inbox"} focus={inboxFocus} />
  </div>
  <div class="shell-body" hidden={tab !== "brains"}>
    <BrainsView focus={brainFocus} active={tab === "brains"} />
  </div>
</div>

<style>
  .shell {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    background: var(--bg);
    color: var(--fg);
  }
  .shell-head {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 14px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-side);
  }
  .shell-logo {
    display: inline-flex;
  }
  .shell-logo img {
    width: 22px;
    height: 22px;
    display: block;
  }
  .shell-title {
    margin: 0;
    font-size: 1.05em;
    font-weight: 650;
  }
  .shell-tabs {
    display: flex;
    gap: 2px;
    margin-left: 8px;
  }
  .shell-tabs button {
    font: inherit;
    font-size: 0.85em;
    padding: 3px 12px;
    border: 1px solid transparent;
    border-radius: 6px;
    background: none;
    color: var(--fg-dim);
    cursor: pointer;
  }
  .shell-tabs button:hover {
    color: var(--fg);
  }
  .shell-tabs button.active {
    color: var(--fg);
    background: var(--bg);
    border-color: var(--border);
    font-weight: 600;
  }
  .shell-spacer {
    flex: 1;
  }
  .shell-version {
    font-size: 0.75em;
    color: var(--fg-dim);
    font-family: var(--font-mono, ui-monospace, monospace);
  }
  .shell-body {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
  }
  .shell-body[hidden] {
    display: none;
  }
</style>
