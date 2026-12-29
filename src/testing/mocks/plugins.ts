// Test-only mock of the ten plugin_* broker commands (05-04). Every command has a handler; all are
// RED stubs today — they reject with the Rust `[plugin/not_implemented] <name>` shape so that a
// vitest run can drive the shim without a backend and missing behavior fails loudly. Later
// broker/UI plans override individual entries in `pluginBehaviors`.
import { PLUGIN_COMMANDS, type PluginCommand } from "../../ipc/plugins";
import { registerMockCommand, type MockHandler } from "../mock-ipc";

/** RED default: reproduce the Rust NotImplemented error shape for a not-yet-built broker. */
const notImplemented =
  (name: string): MockHandler =>
  () => {
    throw `[plugin/not_implemented] ${name}`;
  };

/** Per-command mock behavior. All ten are RED stubs at 05-04; broker plans replace entries here. */
export const pluginBehaviors: Record<PluginCommand, MockHandler> = {
  plugin_list: notImplemented("plugin_list"),
  plugin_install: notImplemented("plugin_install"),
  plugin_activate: notImplemented("plugin_activate"),
  plugin_deactivate: notImplemented("plugin_deactivate"),
  plugin_grants_get: notImplemented("plugin_grants_get"),
  plugin_grants_set: notImplemented("plugin_grants_set"),
  plugin_fs: notImplemented("plugin_fs"),
  plugin_data: notImplemented("plugin_data"),
  plugin_exec: notImplemented("plugin_exec"),
  plugin_http: notImplemented("plugin_http"),
};

export const pluginMockHandlers: Record<string, MockHandler> = {};

for (const name of PLUGIN_COMMANDS) {
  const handler = pluginBehaviors[name];
  pluginMockHandlers[name] = handler;
  registerMockCommand(name, handler);
}
