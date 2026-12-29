import { describe, expect, it } from "vitest";
import type { App, Command, PluginManifest } from "obsidian";
import { createNodePolyfills, electronShim } from "../require-shim/builtins";
import { requireFor, type PluginRuntime } from "../require-shim/resolver";
import { obsidianModule } from "../obsidian-shim/index";
import type { Plugin } from "../obsidian-shim/plugin";
import type { PluginHost } from "../obsidian-shim/plugin";
import { activate } from "./activate";
import { defineFactory, type PluginFactory } from "./define";

const MANIFEST: PluginManifest = {
  id: "hello-command",
  name: "Hello Command",
  version: "1.0.0",
  minAppVersion: "1.13.0",
  author: "test",
  description: "synthetic",
} as PluginManifest;

const APP = {} as App;

function runtimeFor(pluginId: string): PluginRuntime {
  return {
    obsidian: () => obsidianModule(pluginId),
    nodePolyfill: createNodePolyfills(),
    electronShim,
  };
}

/** A command sink + host that records registrations so the test can assert reversal on unload. */
function makeHost(pluginId: string): { host: PluginHost; commands: Map<string, Command> } {
  const commands = new Map<string, Command>();
  const host: PluginHost = {
    token: "tok-" + pluginId,
    pluginId,
    addCommand(command) {
      commands.set(command.id, command);
      return () => commands.delete(command.id);
    },
  };
  return { host, commands };
}

describe("CJS loader activation", () => {
  it("activates the hello-command CJS factory: registers a command, unload() reverses it", async () => {
    // The factory mirrors fixtures/plugins/synthetic/hello-command/main.js. `req` is the wrapper's
    // 3rd positional param (the plugin names it `require`); we name it `req` so the shim-zone
    // no-require lint stays satisfied in this test file.
    const factory: PluginFactory = (module, _exports, req) => {
      const { Plugin } = req("obsidian") as { Plugin: PluginCtor };
      module.exports = class HelloCommandPlugin extends Plugin {
        onload(): void {
          this.addCommand({ id: "say-hello", name: "Say hello", callback: () => {} });
        }
      };
    };
    defineFactory("hello-command", factory);

    const { host, commands } = makeHost("hello-command");
    const result = await activate("hello-command", MANIFEST, {
      app: APP,
      require: requireFor("hello-command", runtimeFor("hello-command")),
      host,
    });

    expect(result.status).toBe("loaded");
    expect(result.plugin).toBeDefined();
    expect(commands.size).toBe(1);

    result.plugin!.unload();
    expect(commands.size).toBe(0);
  });

  it("accepts the `exports.default` CJS export form", async () => {
    const factory: PluginFactory = (_module, exports, req) => {
      const { Plugin } = req("obsidian") as { Plugin: PluginCtor };
      (exports as { default?: unknown }).default = class DefaultFormPlugin extends Plugin {
        onload(): void {
          this.addCommand({ id: "d", name: "D", callback: () => {} });
        }
      };
    };
    defineFactory("default-form", factory);

    const { host, commands } = makeHost("default-form");
    const result = await activate("default-form", { ...MANIFEST, id: "default-form" } as PluginManifest, {
      app: APP,
      require: requireFor("default-form", runtimeFor("default-form")),
      host,
    });

    expect(result.status).toBe("loaded");
    expect(commands.size).toBe(1);
  });

  it("contains a throw inside onload: activate reports failure, does NOT rethrow past activate", async () => {
    const factory: PluginFactory = (module, _exports, req) => {
      const { Plugin } = req("obsidian") as { Plugin: PluginCtor };
      module.exports = class ThrowsOnLoadPlugin extends Plugin {
        onload(): void {
          throw new Error("synthetic throws-on-load failure");
        }
      };
    };
    defineFactory("throws-on-load", factory);

    const { host } = makeHost("throws-on-load");
    const result = await activate("throws-on-load", { ...MANIFEST, id: "throws-on-load" } as PluginManifest, {
      app: APP,
      require: requireFor("throws-on-load", runtimeFor("throws-on-load")),
      host,
    });

    expect(result.status).toBe("failed");
    expect(result.error).toBeInstanceOf(Error);
    expect((result.error as Error).message).toMatch(/throws-on-load/);
  });

  it("throws a clear error when no factory was defined for the id", async () => {
    await expect(
      activate("never-defined", { ...MANIFEST, id: "never-defined" } as PluginManifest, {
        app: APP,
        require: requireFor("never-defined", runtimeFor("never-defined")),
        host: makeHost("never-defined").host,
      }),
    ).rejects.toThrow(/never-defined/);
  });
});

// Minimal ctor shape so the test factories can `extends Plugin` without importing a value from the
// types-only `obsidian` package. The runtime value comes from the shim via require("obsidian").
type PluginCtor = new (app: App, manifest: PluginManifest) => Plugin;
