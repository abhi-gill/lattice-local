<script lang="ts">
  import { onMount } from "svelte";
  import {
    appInfo,
    checkForUpdate,
    getAppState,
    openVaultDialog,
    reopenLastVault,
    setAppState,
    vaultInfo,
  } from "./ipc";
  import type { UpdateInfo } from "./ipc";
  import "./app/shell.css";
  import { registerBuiltinCommands } from "./app/builtin-commands";
  import { installGlobalHotkeys } from "./app/hotkeys";
  import { attachLayoutPersistence, layoutKey, restoreLayout, type LayoutPersistence } from "./app/layout-persistence";
  import { services as getServices } from "./app/services";
  import type { Services } from "./app/services";
  import UpdateBanner from "./UpdateBanner.svelte";
  import Sidebar from "./views/sidebar/Sidebar.svelte";
  import { getSidebarViews, type SidebarSide } from "./views/sidebar/registry";
  import { registerCoreSidebarViews } from "./views/sidebar/registrations";
  import CommandPalette from "./views/palette/CommandPalette.svelte";
  import QuickSwitcher from "./views/switcher/QuickSwitcher.svelte";
  import HistoryModal from "./views/history/HistoryModal.svelte";
  import ControlCenterModal from "./agent/ControlCenterModal.svelte";
  import ConnectorsModal from "./views/brain/settings/ConnectorsModal.svelte";
  import PluginsModal from "./views/plugins/PluginsModal.svelte";
  import RememberModal from "./views/brain/remember/RememberModal.svelte";
  import ProviderSettings from "./views/sync/ProviderSettings.svelte";
  import SyncStatus from "./views/sync/SyncStatus.svelte";
  import SignIn from "./views/auth/SignIn.svelte";
  import { setKnownBrainCount } from "./views/brain/brain-store";
  import { listBrains } from "./ipc/brain";
  import { uiBus } from "./app/ui-bus";
  import CommandCenter from "./views/command-center/CommandCenter.svelte";
  import StatusBar from "./views/status/StatusBar.svelte";
  import AppShell from "./views/shell/AppShell.svelte";

  const SIDEBAR_KEYS: Record<SidebarSide, string> = { left: "ui:sidebar-width", right: "ui:sidebar-width:right" };
  const COLLAPSED_KEY = (side: SidebarSide) => `ui:sidebar-collapsed:${side}`;
  const SIDEBAR_DEFAULT = 260;
  const SIDEBAR_MIN = 160;
  const SIDEBAR_MAX = 520;

  let name = $state("Lattice");
  let version = $state("");
  let vaultPath = $state<string | null>(null);
  let vaultId = $state("default");
  let vaultName = $state("");
  let svc = $state<Services | null>(null);
  let update = $state<UpdateInfo | null>(null);
  // Primary surface is the Fleet Control Center (no Obsidian vault needed). The vault-backed
  // workspace (editor/sidebars/palette) is shelved behind this flag — kept compiled, not deleted,
  // so it stays reversible. See docs/RESCOPE.md.
  let showLegacyWorkspace = $state(false);
  let widths = $state<Record<SidebarSide, number>>({ left: SIDEBAR_DEFAULT, right: SIDEBAR_DEFAULT });
  let collapsed = $state<Record<SidebarSide, boolean>>({ left: false, right: false });
  registerCoreSidebarViews();
  const hasRight = $derived(getSidebarViews("right").length > 0);
  let error = $state<string | null>(null);
  let opening = false;
  let layoutSaver: LayoutPersistence | null = null;
  let uninstallHotkeys: (() => void) | null = null;

  const clamp = (w: number) => Math.min(SIDEBAR_MAX, Math.max(SIDEBAR_MIN, Math.round(w)));

  onMount(async () => {
    try {
      const info = await appInfo();
      name = info.name;
      version = info.version;
    } catch {
      // Not running inside the Tauri shell (plain browser / tests).
    }
  });

  // Search lives in the left sidebar: make sure it is visible when the command fires.
  onMount(() => {
    const ref = uiBus.on("openSearch", () => {
      if (collapsed.left) toggleSidebar("left");
    });
    return () => uiBus.offref(ref);
  });

  // Agent panel lives in the right sidebar: make sure it is visible when a show-* command fires.
  onMount(() => {
    const ref = uiBus.on("openAgentPanel", () => {
      if (collapsed.right) toggleSidebar("right");
    });
    return () => uiBus.offref(ref);
  });

  onMount(() => {
    const ref = uiBus.on("openBookmarks", () => {
      if (collapsed.left) toggleSidebar("left");
    });
    return () => uiBus.offref(ref);
  });

  onMount(async () => {
    try {
      update = await checkForUpdate();
    } catch {
      // Offline or feed unreachable: stay silent, never break the app.
    }
  });

  onMount(() => {
    void (async () => {
      try {
        for (const side of ["left", "right"] as const) {
          const saved = Number(await getAppState(SIDEBAR_KEYS[side]));
          if (Number.isFinite(saved) && saved > 0) widths[side] = clamp(saved);
          collapsed[side] = (await getAppState(COLLAPSED_KEY(side))) === "1";
        }
      } catch {
        // Keep the default widths.
      }
      // The vault-backed workspace is shelved; don't open + index a vault nobody can see.
      if (!showLegacyWorkspace) return;
      try {
        const last = await reopenLastVault();
        if (last) await enterVault(last);
      } catch {
        // Nothing to reopen (or Rust refused): show the Open vault screen.
      }
    })();
    // Best effort: the debounced layout save may still be pending when the window goes away.
    const onHide = () => void layoutSaver?.flush();
    window.addEventListener("pagehide", onHide);
    return () => {
      window.removeEventListener("pagehide", onHide);
      layoutSaver?.dispose();
      uninstallHotkeys?.();
      uninstallHotkeys = null;
      svc?.vault.dispose();
    };
  });

  async function enterVault(path: string) {
    if (opening) return;
    opening = true;
    error = null;
    try {
      const s = getServices();
      // Save the outgoing vault's layout before its tabs are closed.
      if (layoutSaver) {
        await layoutSaver.flush();
        layoutSaver.dispose();
        layoutSaver = null;
      }
      // Switching vaults: drop open tabs (flushes dirty buffers) and the old watcher first.
      for (const leaf of [...s.workspace.getLeaves()]) await s.workspace.closeLeaf(leaf);
      s.vault.dispose();
      await s.vault.start();
      // Not awaited: the explorer and editor are usable while Rust is still scanning.
      void s.metadataCache.start();
      try {
        const info = await vaultInfo();
        vaultId = info.id;
        vaultName = info.name;
      } catch {
        vaultId = "default";
        vaultName = "";
      }
      try {
        await s.bookmarks.reload(); // per-vault app-private store
      } catch {
        // Bookmarks are best effort: the panel shows an empty list.
      }
      // Prime the synchronous "two or more brains" hint used by the palette (best effort).
      void listBrains()
        .then((l) => setKnownBrainCount(l.length))
        .catch(() => undefined);
      registerBuiltinCommands(s, { toggleSidebar, brain: { vaultId, state: { get: getAppState, set: setAppState } } });
      uninstallHotkeys ??= installGlobalHotkeys(s.commands);
      // Restore tabs, splits, modes and cursors once the vault is loaded; then start saving changes.
      let stored: string | null = null;
      try {
        stored = await getAppState(layoutKey(vaultId));
      } catch {
        stored = null;
      }
      await restoreLayout(s.workspace, stored);
      layoutSaver = attachLayoutPersistence(s.workspace, vaultId, { set: setAppState });
      svc = s;
      vaultPath = path;
    } catch (e) {
      error = String(e);
    } finally {
      opening = false;
    }
  }

  async function openVault() {
    try {
      const path = await openVaultDialog();
      if (path) await enterVault(path);
    } catch (e) {
      error = String(e);
    }
  }

  function toggleSidebar(side: SidebarSide) {
    collapsed[side] = !collapsed[side];
    void setAppState(COLLAPSED_KEY(side), collapsed[side] ? "1" : "0").catch(() => undefined);
  }

  function startResize(side: SidebarSide, e: PointerEvent) {
    const handle = e.currentTarget as HTMLElement;
    handle.setPointerCapture(e.pointerId);
    const startX = e.clientX;
    const startW = widths[side];
    const dir = side === "left" ? 1 : -1;
    const move = (ev: PointerEvent) => {
      widths[side] = clamp(startW + dir * (ev.clientX - startX));
    };
    const up = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      handle.removeEventListener("pointercancel", up);
      void setAppState(SIDEBAR_KEYS[side], String(widths[side])).catch(() => undefined);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
    handle.addEventListener("pointercancel", up);
  }

  function resizeKey(side: SidebarSide, e: KeyboardEvent) {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    const grow = (e.key === "ArrowRight") === (side === "left");
    widths[side] = clamp(widths[side] + (grow ? 16 : -16));
    void setAppState(SIDEBAR_KEYS[side], String(widths[side])).catch(() => undefined);
  }
</script>

<div class="lattice-shell" class:has-vault={svc !== null}>
  {#if update}<UpdateBanner {update} />{/if}

  {#if !showLegacyWorkspace}
    <AppShell />
  {:else if svc}
    <div
      class="lattice-layout"
      class:left-collapsed={collapsed.left}
      class:right-collapsed={collapsed.right || !hasRight}
      style:--sidebar-w="{widths.left}px"
      style:--sidebar-r-w="{widths.right}px"
    >
      <aside class="lattice-sidebar" aria-label="Sidebar" hidden={collapsed.left}>
        <header class="lattice-sidebar-head">
          <span class="vault-path" title={vaultPath}>{vaultPath}</span>
          <button type="button" class="link" onclick={openVault}>Switch vault</button>
          <button type="button" class="link" aria-label="Collapse left sidebar" onclick={() => toggleSidebar("left")}>&laquo;</button>
        </header>
        <Sidebar side="left" services={svc} {vaultId} state={{ get: getAppState, set: setAppState }} />
        <footer class="lattice-footer">
          <span>{name} {version}</span>
          <SyncStatus compact />
        </footer>
      </aside>
      {#if !collapsed.left}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
        <div
          class="lattice-resize"
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize left sidebar"
          aria-valuenow={widths.left}
          aria-valuemin={SIDEBAR_MIN}
          aria-valuemax={SIDEBAR_MAX}
          tabindex="0"
          onpointerdown={(e) => startResize("left", e)}
          onkeydown={(e) => resizeKey("left", e)}
        ></div>
      {/if}
      <main class="lattice-main">
        {#if collapsed.left || hasRight}
        <div class="lattice-main-bar">
          {#if collapsed.left}
            <button type="button" class="link" aria-label="Expand left sidebar" onclick={() => toggleSidebar("left")}>&raquo;</button>
          {/if}
          <span class="spacer"></span>
          {#if hasRight}
            <button
              type="button"
              class="link"
              aria-label={collapsed.right ? "Expand right sidebar" : "Collapse right sidebar"}
              onclick={() => toggleSidebar("right")}>{collapsed.right ? "\u00ab" : "\u00bb"}</button
            >
          {/if}
        </div>
        {/if}
        <CommandCenter services={svc} {vaultId} {vaultName} state={{ get: getAppState, set: setAppState }} />
        <StatusBar />
      </main>
      {#if hasRight && !collapsed.right}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
        <div
          class="lattice-resize lattice-resize-right"
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize right sidebar"
          aria-valuenow={widths.right}
          aria-valuemin={SIDEBAR_MIN}
          aria-valuemax={SIDEBAR_MAX}
          tabindex="0"
          onpointerdown={(e) => startResize("right", e)}
          onkeydown={(e) => resizeKey("right", e)}
        ></div>
        <aside class="lattice-sidebar lattice-sidebar-right" aria-label="Right sidebar">
          <Sidebar side="right" services={svc} {vaultId} state={{ get: getAppState, set: setAppState }} />
        </aside>
      {/if}
    </div>
    <CommandPalette services={svc} state={{ get: getAppState, set: setAppState }} />
    <QuickSwitcher services={svc} />
    <HistoryModal services={svc} />
    <ControlCenterModal services={svc} />
    <ConnectorsModal />
    <PluginsModal />
    <RememberModal />
    <!-- Phase 3 sync/auth settings, reachable from the command palette; the sync chip in the footer opens Sync. -->
    <ProviderSettings
      onopenfile={(p) => {
        const f = svc?.vault.getFileByPath(p);
        if (f) void svc?.workspace.openFile(f);
      }}
    />
    <SignIn />
  {:else}
    <main class="lattice-welcome">
      <h1>{name}</h1>
      <p>{version}</p>
      <button type="button" onclick={openVault}>Open vault</button>
      {#if error}<p class="lattice-error" role="alert">{error}</p>{/if}
    </main>
  {/if}
</div>
