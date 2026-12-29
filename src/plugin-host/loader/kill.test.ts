// Soft + Rust kill teardown (PLGN-07, Pattern 4, D-01). Proves `kill()` reverses EVERY in-realm
// effect through the Component tree (commands/views/editor-extensions) AND drives the Rust
// `plugin_deactivate` broker (token revoke + child kill + persisted disable), and that a second
// kill is an idempotent no-op.
import { StateField } from "@codemirror/state";
import type { App, Command, PluginManifest } from "obsidian";
import { beforeEach, describe, expect, it } from "vitest";
import { BufferStore } from "../../app/BufferStore";
import { Workspace } from "../../app/Workspace";
import { Vault } from "../../model/Vault";
import { FakeBackend } from "../../model/testing-backend";
import { installMockIpc, registerMockCommand } from "../../testing/mock-ipc";
import { __resetPluginExtensions, currentPluginExtensions } from "../obsidian-shim/editor-fields";
import { obsidianModule } from "../obsidian-shim/index";
import type { Plugin } from "../obsidian-shim/plugin";
import { ItemView } from "../obsidian-shim/view";
import { WorkspaceFacade } from "../obsidian-shim/workspace-facade";
import { createNodePolyfills, electronShim } from "../require-shim/builtins";
import { requireFor, type PluginRuntime } from "../require-shim/resolver";
import { activate, type ActivationResult } from "./activate";
import { defineFactory, type PluginFactory } from "./define";
import { buildPluginHost } from "./host";
import { kill } from "./kill";

installMockIpc();

const VIEW_TYPE = "kill-me-view";

const MANIFEST: PluginManifest = {
  id: "kill-me",
  name: "Kill Me",
  version: "1.0.0",
  minAppVersion: "1.13.0",
  author: "test",
  description: "synthetic kill-switch fixture",
} as PluginManifest;

type PluginCtor = new (app: App, manifest: PluginManifest) => Plugin;

function runtimeFor(pluginId: string): PluginRuntime {
  return { obsidian: () => obsidianModule(pluginId), nodePolyfill: createNodePolyfills(), electronShim };
}

async function makeFacade(): Promise<WorkspaceFacade> {
  const backend = new FakeBackend({ "a.md": "alpha\n" });
  const vault = new Vault(backend);
  await vault.load();
  const buffers = new BufferStore(vault, () => []);
  const ws = new Workspace(vault, buffers);
  const app = { vault } as unknown as App;
  return new WorkspaceFacade(ws, app);
}

/** The StateField the synthetic plugin registers; captured so the test can watch the compartment. */
const pluginField = StateField.define<number>({ create: () => 0, update: (v) => v });

/** A synthetic ItemView the plugin registers (exercises the view-type registry teardown). */
class KillMeView extends ItemView {
  getViewType(): string {
    return VIEW_TYPE;
  }
  getDisplayText(): string {
    return "Kill me";
  }
}

/** Activate a synthetic plugin that registers a command, a view, and an editor extension. */
async function activateKillMe(facade: WorkspaceFacade): Promise<{
  result: ActivationResult;
  commands: Map<string, Command>;
}> {
  const factory: PluginFactory = (module, _exports, req) => {
    const { Plugin } = req("obsidian") as { Plugin: PluginCtor };
    module.exports = class KillMePlugin extends Plugin {
      onload(): void {
        this.addCommand({ id: "do-thing", name: "Do thing", callback: () => {} });
        // Cast the creator at the seam: KillMeView is a shim View subclass (protected onOpen), which
        // is not nominally assignable to obsidian's `View` return type — the real loader casts here too.
        const createView = (leaf: unknown): KillMeView => new KillMeView(leaf as never);
        this.registerView(VIEW_TYPE, createView as never);
        this.registerEditorExtension(pluginField);
      }
    };
  };
  defineFactory("kill-me", factory);

  const built = buildPluginHost({ token: "tok-kill-me", pluginId: "kill-me", workspace: facade });
  const result = await activate("kill-me", MANIFEST, {
    app: facade.app,
    require: requireFor("kill-me", runtimeFor("kill-me")),
    host: built.host,
  });
  return { result, commands: built.commands };
}

describe("kill() — soft teardown + Rust deactivate (PLGN-07)", () => {
  beforeEach(() => {
    __resetPluginExtensions();
  });

  it("removes commands, unregisters the view type, drops the editor extension, and calls plugin_deactivate", async () => {
    const deactivated: string[] = [];
    registerMockCommand("plugin_deactivate", (args) => {
      deactivated.push(String(args.id));
      return null;
    });

    const facade = await makeFacade();
    const { result, commands } = await activateKillMe(facade);

    // Baseline: the plugin registered all three effects.
    expect(result.status).toBe("loaded");
    expect(commands.size).toBe(1);
    expect(facade.workspace.hasViewType(VIEW_TYPE)).toBe(true);
    expect(currentPluginExtensions()).toContain(pluginField);

    await kill(result);

    // Soft kill reversed every in-realm effect (the registry is clean).
    expect(commands.size).toBe(0);
    expect(facade.workspace.hasViewType(VIEW_TYPE)).toBe(false);
    expect(currentPluginExtensions()).not.toContain(pluginField);
    // Rust kill ran: the deactivate broker was invoked with the plugin id (token revoke + child kill).
    expect(deactivated).toEqual(["kill-me"]);
  });

  it("is idempotent: a second kill tears down nothing new and does not throw", async () => {
    const deactivated: string[] = [];
    registerMockCommand("plugin_deactivate", (args) => {
      deactivated.push(String(args.id));
      return null;
    });

    const facade = await makeFacade();
    const { result, commands } = await activateKillMe(facade);

    await kill(result);
    await expect(kill(result)).resolves.toBeUndefined();

    expect(commands.size).toBe(0);
    expect(facade.workspace.hasViewType(VIEW_TYPE)).toBe(false);
    expect(currentPluginExtensions()).not.toContain(pluginField);
    // Deactivate is a crash-durable, idempotent Rust op — calling it twice is a success no-op.
    expect(deactivated).toEqual(["kill-me", "kill-me"]);
  });
});
