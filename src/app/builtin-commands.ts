// Aggregates every feature plan's register*Commands into ONE call for the composition root, and adds the
// app-level commands that have no feature home (palette, switcher, new note, tab cycling).
import { uniqueName } from "../views/explorer/tree-model";
import { cycleTab } from "../views/editor/WorkspaceView.svelte";
import { registerSidebarCommands } from "../views/sidebar/registrations";
import type { SidebarSide } from "../views/sidebar/registry";
import { cycleActiveBrain, getKnownBrainCount } from "../views/brain/brain-store";
import type { StateKV } from "../views/explorer/tree-model";
import { registerAgentCommands } from "../agent/agent-commands";
import { registerEditorCommands } from "./editor-commands";
import { registerLinkCommands } from "./link-commands";
import type { Services } from "./services";
import { uiBus, uiHasListener } from "./ui-bus";

export interface BuiltinOptions {
  /** Flips a sidebar's collapsed state in the shell. */
  toggleSidebar: (side: SidebarSide) => void;
  /** Per-vault UI state for the active-brain switch command. Omitted in tests that do not need it. */
  brain?: { vaultId: string; state: StateKV };
}

/** Brain commands: no default hotkeys. */
export function registerBrainCommands(services: Services, opts: BuiltinOptions): void {
  const { commands } = services;
  commands.addCommand({ id: "brain:search", name: "Brain: search", callback: () => uiBus.trigger("openBrainSearch") });
  commands.addCommand({
    id: "brain:remember",
    name: "Brain: remember",
    // Unavailable until the Remember dialog is mounted. Opening only shows the dialog; nothing is sent without a click (D-06).
    checkCallback: (checking) => {
      if (!uiHasListener("openRemember")) return false;
      if (!checking) uiBus.trigger("openRemember");
      return true;
    },
  });
  commands.addCommand({ id: "brain:manage", name: "Brain: manage brains", callback: () => uiBus.trigger("openConnectors") });
  // Sync + account (Phase 3). Unavailable until their settings panels are mounted in the shell.
  commands.addCommand({
    id: "sync:settings",
    name: "Sync: open sync settings",
    checkCallback: (checking) => {
      if (!uiHasListener("openSyncSettings")) return false;
      if (!checking) uiBus.trigger("openSyncSettings");
      return true;
    },
  });
  commands.addCommand({
    id: "auth:settings",
    name: "Account: sign in / manage account",
    checkCallback: (checking) => {
      if (!uiHasListener("openAuthSettings")) return false;
      if (!checking) uiBus.trigger("openAuthSettings");
      return true;
    },
  });
  commands.addCommand({
    id: "plugins:manage",
    name: "Community plugins: manage",
    // Settings > Community plugins (PLGN-06, 05-22 B3). Unavailable until the panel is mounted;
    // opening only shows the curated set — nothing installs/activates/grants without a click, and a
    // grant widening is native-confirmed in Rust (D-06).
    checkCallback: (checking) => {
      if (!uiHasListener("openPlugins")) return false;
      if (!checking) uiBus.trigger("openPlugins");
      return true;
    },
  });
  commands.addCommand({
    id: "brain:switch",
    name: "Brain: switch to next brain",
    // Unavailable (hidden from the palette) until at least two brains are known.
    checkCallback: (checking) => {
      if (!opts.brain || getKnownBrainCount() < 2) return false;
      if (!checking) {
        const { vaultId, state } = opts.brain;
        void cycleActiveBrain(state, vaultId)
          .then((name) => name && uiBus.trigger("brainsChanged"))
          .catch(() => undefined);
      }
      return true;
    },
  });
}

/** Creates `Untitled.md` (collision-safe) in the active file's folder and opens it. Create, not write. */
export async function createNewNote(services: Services): Promise<void> {
  const folder = services.workspace.getActiveFile()?.parent ?? services.vault.getRoot();
  const name = uniqueName(folder);
  const path = folder.isRoot() ? name : `${folder.path}/${name}`;
  const file = await services.vault.create(path, "");
  await services.workspace.openFile(file, { newLeaf: true });
}

/** NAV-11: `bookmarks:bookmark-current-file` (toggle, label follows state) and `bookmarks:open` (reveal panel). */
export function registerBookmarkCommands(services: Services): void {
  const { commands, workspace, bookmarks } = services;
  const active = () => workspace.getActiveFile();
  commands.addCommand({
    id: "bookmarks:bookmark-current-file",
    // Getter: the palette reads the label when it opens, so it always reflects the active file's state.
    get name() {
      const f = active();
      return f && bookmarks.isBookmarked(f.path) ? "Remove bookmark from current file" : "Bookmark current file";
    },
    checkCallback: (checking) => {
      const f = active();
      if (!f) return false;
      if (!checking) void bookmarks.ensureLoaded().then(() => bookmarks.toggle(f.path));
      return true;
    },
  });
  commands.addCommand({ id: "bookmarks:open", name: "Open bookmarks", callback: () => uiBus.trigger("openBookmarks") });
}

export function registerBuiltinCommands(services: Services, opts: BuiltinOptions): void {
  const { commands, workspace } = services;
  registerSidebarCommands(commands, opts.toggleSidebar);
  registerEditorCommands(services);
  registerLinkCommands(services);

  commands.addCommand({
    id: "command-palette:open",
    name: "Open command palette",
    hotkeys: [{ modifiers: ["Mod"], key: "p" }],
    callback: () => uiBus.trigger("openPalette"),
  });
  commands.addCommand({
    id: "switcher:open",
    name: "Open quick switcher",
    hotkeys: [{ modifiers: ["Mod"], key: "o" }],
    // Unavailable until the switcher overlay mounts and subscribes.
    checkCallback: (checking) => {
      if (!uiHasListener("openSwitcher")) return false;
      if (!checking) uiBus.trigger("openSwitcher");
      return true;
    },
  });
  commands.addCommand({
    id: "global-search:open",
    name: "Search in all files",
    hotkeys: [{ modifiers: ["Mod", "Shift"], key: "f" }],
    callback: () => uiBus.trigger("openSearch"),
  });
  registerBookmarkCommands(services);
  registerBrainCommands(services, opts);
  registerAgentCommands(services, { state: opts.brain?.state });
  commands.addCommand({
    id: "file-recovery:open",
    name: "File recovery: open version history",
    // Needs an active note and the mounted dialog.
    checkCallback: (checking) => {
      if (!uiHasListener("openHistory") || !services.workspace.getActiveFile()) return false;
      if (!checking) uiBus.trigger("openHistory");
      return true;
    },
  });
  commands.addCommand({
    id: "file:new-note",
    name: "Create new note",
    hotkeys: [{ modifiers: ["Mod"], key: "n" }],
    callback: () => void createNewNote(services),
  });
  const multiTab = () => workspace.activeTabs.children.length > 1;
  commands.addCommand({
    id: "workspace:next-tab",
    name: "Go to next tab",
    hotkeys: [{ modifiers: ["Ctrl"], key: "Tab" }],
    checkCallback: (checking) => {
      if (!multiTab()) return false;
      if (!checking) cycleTab(workspace, 1);
      return true;
    },
  });
  commands.addCommand({
    id: "workspace:previous-tab",
    name: "Go to previous tab",
    hotkeys: [{ modifiers: ["Ctrl", "Shift"], key: "Tab" }],
    checkCallback: (checking) => {
      if (!multiTab()) return false;
      if (!checking) cycleTab(workspace, -1);
      return true;
    },
  });
}
