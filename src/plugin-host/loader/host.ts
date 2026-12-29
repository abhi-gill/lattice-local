// Build the `PluginHost` effect sink for one activation (05-14 convergence, Pattern 4/5).
//
// The sub-plans (05-12/05-13) built the registries; they explicitly left the WIRING to the
// convergence plan: this module connects a plugin's lifecycle methods (`registerView`,
// `registerExtensions`, `registerEditorExtension`, `addSettingTab`, `addCommand`) to the real sinks
// — the live Workspace view registry (via the WorkspaceFacade) and the CM6 pluginExtensions
// compartment (editor-fields) — so an unmodified plugin's `onload()` produces real, reversible
// effects. Every sink returns a disposer the Plugin's Component stack records, so `unload()` reverses
// the whole plugin (the Pattern 4 kill substrate).
//
// Identity is the Rust-minted per-activation token (D-05), carried on the host and never derived
// from a JS-supplied id. Effects that have no host facade yet (ribbon/status-bar/suggest/post-
// processor/hover) are simply left unset; plugin.ts degrades them to no-op disposers, never a crash.
import type { Command, PluginSettingTab } from "obsidian";
import { registerEditorExtension as registerCmExtension } from "../obsidian-shim/editor-fields";
import type { PluginHost } from "../obsidian-shim/plugin";
import type { PluginViewCreator, WorkspaceFacade } from "../obsidian-shim/workspace-facade";

export interface PluginHostDeps {
  /** The Rust-minted per-activation token (D-05) — the only identity the brokers trust. */
  token: string;
  pluginId: string;
  /** The live Workspace facade; registerView/registerExtensions route here (05-12). */
  workspace: WorkspaceFacade;
}

/** What `buildPluginHost` returns: the host sink + the collectors the UI shell reads. */
export interface BuiltHost {
  host: PluginHost;
  /** Setting tabs the plugin added (the settings UI renders these; display() is called by the shell). */
  settingTabs: PluginSettingTab[];
  /** Commands the plugin added (prefixed by plugin id in plugin.ts), for the command palette. */
  commands: Map<string, Command>;
}

/**
 * Wire a PluginHost whose effects land on the live Workspace + CM compartment. The returned
 * `settingTabs`/`commands` collectors let the Lattice shell surface the plugin's setting tab and
 * commands; both are reversed by the disposers the Plugin records (so unload clears them).
 */
export function buildPluginHost(deps: PluginHostDeps): BuiltHost {
  const { workspace } = deps;
  const settingTabs: PluginSettingTab[] = [];
  const commands = new Map<string, Command>();

  const host: PluginHost = {
    token: deps.token,
    pluginId: deps.pluginId,

    addCommand(command: Command): () => void {
      commands.set(command.id, command);
      return () => {
        commands.delete(command.id);
      };
    },

    removeCommand(commandId: string): void {
      commands.delete(commandId);
    },

    addSettingTab(tab: PluginSettingTab): () => void {
      settingTabs.push(tab);
      return () => {
        const i = settingTabs.indexOf(tab);
        if (i >= 0) settingTabs.splice(i, 1);
      };
    },

    // registerView / registerExtensions route to the live Workspace view registry (05-12). The
    // WorkspaceFacade's ViewCreator is structurally the obsidian one; cast at the seam.
    registerView(type: string, viewCreator): () => void {
      return workspace.registerView(type, viewCreator as unknown as PluginViewCreator);
    },

    registerExtensions(extensions: string[], viewType: string): () => void {
      return workspace.registerExtensions(extensions, viewType);
    },

    // registerEditorExtension pushes into the pluginExtensions compartment and reconfigures every
    // live editor now (Pitfall 8), so a late registration is not a no-op.
    registerEditorExtension(extension): () => void {
      return registerCmExtension(extension);
    },
  };

  return { host, settingTabs, commands };
}
