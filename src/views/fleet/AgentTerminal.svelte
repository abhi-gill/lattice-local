<script lang="ts">
  // Embedded interactive terminal for a single local Herdr agent.
  // Uses ghostty-web (Ghostty's VT parser compiled to WASM) over Lattice's Rust portable-pty IPC.
  import { onDestroy, onMount } from "svelte";
  import { Terminal, FitAddon } from "ghostty-web";
  import { loadGhostty } from "./ghostty-loader";
  import {
    decodeBase64,
    herdTerminalClose,
    herdTerminalOpen,
    herdTerminalResize,
    herdTerminalWrite,
    onTerminalData,
    onTerminalExit,
  } from "../../ipc/fleet";

  let {
    fleet,
    agent,
  }: {
    fleet: string;
    agent: string;
  } = $props();

  let host = $state<HTMLDivElement | null>(null);
  let status = $state<"connecting" | "live" | "exited" | "error">("connecting");
  let statusMsg = $state<string>("starting ghostty-web…");

  let term: Terminal | null = null;
  let fitAddon: FitAddon | null = null;
  let sessionId: string | null = null;
  let unlistenData: (() => void) | null = null;
  let unlistenExit: (() => void) | null = null;
  let disposed = false;
  let winResizeHandler: (() => void) | null = null;

  async function teardown(): Promise<void> {
    const id = sessionId;
    sessionId = null;
    if (winResizeHandler) {
      window.removeEventListener("resize", winResizeHandler);
      winResizeHandler = null;
    }
    if (unlistenData) {
      unlistenData();
      unlistenData = null;
    }
    if (unlistenExit) {
      unlistenExit();
      unlistenExit = null;
    }
    if (fitAddon) {
      fitAddon.dispose();
      fitAddon = null;
    }
    if (term) {
      term.dispose();
      term = null;
    }
    if (id) {
      try {
        await herdTerminalClose(id);
      } catch {
        // Session may already be gone after exit.
      }
    }
  }

  async function connect(): Promise<void> {
    if (disposed || !host) return;
    await teardown();
    if (disposed || !host) return;

    status = "connecting";
    statusMsg = "loading terminal engine…";

    try {
      const ghostty = await loadGhostty();
      if (disposed || !host) return;

      const t = new Terminal({
        ghostty,
        fontSize: 12,
        fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace',
        cursorBlink: true,
        scrollback: 5000,
      });
      const fit = new FitAddon();
      t.loadAddon(fit);
      t.open(host);
      fit.fit();
      fit.observeResize();

      term = t;
      fitAddon = fit;
      winResizeHandler = () => {
        if (!disposed && fitAddon) fitAddon.fit();
      };
      window.addEventListener("resize", winResizeHandler);

      const initialCols = t.cols || 80;
      const initialRows = t.rows || 24;

      // Register listeners before opening PTY so early output bytes are not dropped.
      let pending: { id: string; bytes: Uint8Array }[] = [];
      unlistenData = await onTerminalData((payload) => {
        if (disposed) return;
        const bytes = decodeBase64(payload.data);
        if (!sessionId) {
          pending.push({ id: payload.id, bytes });
          return;
        }
        if (payload.id === sessionId) {
          t.write(bytes);
        }
      });

      unlistenExit = await onTerminalExit((payload) => {
        if (disposed || !sessionId || payload.id !== sessionId) return;
        sessionId = null;
        status = "exited";
        statusMsg = payload.code === null ? "detached" : `exited (${payload.code})`;
      });

      t.onData((data) => {
        if (!sessionId) return;
        void herdTerminalWrite(sessionId, data);
      });

      t.onResize(({ cols, rows }) => {
        if (!sessionId) return;
        void herdTerminalResize(sessionId, cols, rows);
      });

      statusMsg = `attaching to ${agent}…`;
      const id = await herdTerminalOpen(fleet, agent, initialCols, initialRows);
      if (disposed) {
        void herdTerminalClose(id);
        return;
      }
      sessionId = id;
      status = "live";
      statusMsg = "live · detach with ctrl+b q";

      for (const p of pending) {
        if (p.id === id) t.write(p.bytes);
      }
      pending = [];
      fit.fit();
      void herdTerminalResize(id, t.cols || initialCols, t.rows || initialRows);
      requestAnimationFrame(() => {
        if (!disposed && fitAddon) fitAddon.fit();
      });
      t.focus();
    } catch (e) {
      if (disposed) return;
      status = "error";
      statusMsg = String(e);
    }
  }

  onMount(() => {
    void connect();
  });

  onDestroy(() => {
    disposed = true;
    void teardown();
  });
</script>

<div class="agent-term" data-testid="agent-terminal">
  <div class="agent-term-bar">
    <span class="agent-term-dot {status}"></span>
    <span class="agent-term-status" data-testid="agent-terminal-status">{statusMsg}</span>
    <span class="agent-term-spacer"></span>
    {#if status === "exited" || status === "error"}
      <button
        type="button"
        class="fcc-btn"
        onclick={() => void connect()}
        data-testid="agent-terminal-reconnect"
      >Reconnect</button>
    {:else if status === "live"}
      <button
        type="button"
        class="fcc-btn"
        onclick={() => void teardown().then(() => { status = "exited"; statusMsg = "disconnected"; })}
        data-testid="agent-terminal-disconnect"
      >Disconnect</button>
    {/if}
  </div>
  <div class="agent-term-host" bind:this={host}></div>
</div>

<style>
  .agent-term {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    background: var(--bg);
  }
  .agent-term-bar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 12px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-side);
    font-size: 11px;
    color: var(--fg-dim);
  }
  .agent-term-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--fg-dim);
    flex: 0 0 auto;
  }
  .agent-term-dot.live {
    background: #3fb950;
  }
  .agent-term-dot.connecting {
    background: #d29922;
  }
  .agent-term-dot.error {
    background: #f85149;
  }
  .agent-term-status {
    font-family: var(--font-mono);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .agent-term-spacer {
    flex: 1;
  }
  .agent-term-host {
    position: relative;
    flex: 1;
    min-height: 0;
    width: 100%;
    overflow: hidden;
    padding: 6px 10px 10px 10px;
    box-sizing: border-box;
    caret-color: transparent;
    outline: none;
  }
  .agent-term-host :global(canvas),
  .agent-term-host :global(textarea) {
    caret-color: transparent;
    outline: none;
  }
  .fcc-btn {
    font: inherit;
    font-size: 1em;
    padding: 2px 10px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    color: var(--fg);
    cursor: pointer;
  }
  .fcc-btn:hover:not(:disabled) {
    border-color: var(--accent);
  }
</style>
