// Editor commands that act on the active Markdown leaf. Aggregated by plan 01-21.
import { setMode, type EditorMode } from "../editor/extensions";
import type { Services } from "./services";
import { MarkdownViewModel, type WorkspaceLeaf } from "./Workspace";

/** Applies a mode to a markdown leaf (model + that leaf's mounted editor). Returns whether it applied. */
export function setLeafModeFor(services: Services, leaf: WorkspaceLeaf | null, mode: EditorMode): boolean {
  const view = leaf?.view;
  if (!(view instanceof MarkdownViewModel)) return false;
  if (mode === "reading" && view.mode !== "reading") view.previousEditMode = view.mode === "source" ? "source" : "live";
  view.mode = mode;
  const ev = view.editorView ?? view.entry.view;
  if (ev) setMode(ev, mode);
  services.workspace.trigger("layout-change");
  return true;
}

/** Applies a mode to the active markdown leaf. */
export function setLeafMode(services: Services, mode: EditorMode): boolean {
  return setLeafModeFor(services, services.workspace.activeLeaf, mode);
}

/** Live <-> Source. Unavailable in reading view (leave it first). */
export function toggleSourceMode(services: Services): boolean {
  const view = services.workspace.activeLeaf?.view;
  if (!(view instanceof MarkdownViewModel) || view.mode === "reading") return false;
  return setLeafMode(services, view.mode === "source" ? "live" : "source");
}

/** Reading <-> the edit mode it was entered from. */
export function toggleReadingView(services: Services, leaf: WorkspaceLeaf | null = services.workspace.activeLeaf): boolean {
  const view = leaf?.view;
  if (!(view instanceof MarkdownViewModel)) return false;
  return setLeafModeFor(services, leaf, view.mode === "reading" ? view.previousEditMode : "reading");
}

export function registerEditorCommands(services: Services): void {
  const isMd = () => services.workspace.activeLeaf?.view instanceof MarkdownViewModel;
  services.commands.addCommand({
    id: "editor:toggle-source-mode",
    name: "Toggle Live Preview/Source mode",
    checkCallback: (checking) => {
      const view = services.workspace.activeLeaf?.view;
      if (!(view instanceof MarkdownViewModel) || view.mode === "reading") return false;
      if (!checking) toggleSourceMode(services);
      return true;
    },
  });
  services.commands.addCommand({
    id: "markdown:toggle-preview",
    name: "Toggle reading view",
    hotkeys: [{ modifiers: ["Mod"], key: "E" }],
    checkCallback: (checking) => {
      if (!isMd()) return false;
      if (!checking) toggleReadingView(services);
      return true;
    },
  });
  services.commands.addCommand({
    id: "workspace:split-vertical",
    name: "Split right",
    hotkeys: [{ modifiers: ["Mod"], key: "\\" }],
    checkCallback: (checking) => {
      const leaf = services.workspace.activeLeaf;
      if (!leaf) return false;
      if (!checking) services.workspace.splitLeaf(leaf, "vertical");
      return true;
    },
  });
  services.commands.addCommand({
    id: "workspace:split-horizontal",
    name: "Split down",
    hotkeys: [{ modifiers: ["Mod", "Shift"], key: "\\" }],
    checkCallback: (checking) => {
      const leaf = services.workspace.activeLeaf;
      if (!leaf) return false;
      if (!checking) services.workspace.splitLeaf(leaf, "horizontal");
      return true;
    },
  });
  services.commands.addCommand({
    id: "workspace:close",
    name: "Close tab",
    hotkeys: [{ modifiers: ["Mod"], key: "W" }],
    checkCallback: (checking) => {
      const leaf = services.workspace.activeLeaf;
      if (!leaf) return false;
      if (!checking) void services.workspace.closeLeaf(leaf);
      return true;
    },
  });
}
