import { describe, expect, it, vi } from "vitest";
import { FakeBackend } from "../model/testing-backend";
import { createServices } from "../app/services";
import { registerBuiltinCommands } from "../app/builtin-commands";
import { uiBus } from "../app/ui-bus";
import { registerAgentCommands } from "./agent-commands";

async function setup() {
  const services = createServices(new FakeBackend({ "a.md": "# a\n" }));
  await services.vault.load();
  return services;
}
const IDS = ["agent:open-control-center", "agent:show-board", "agent:show-jobs", "agent:show-lint", "agent:rerun-lint"];

describe("registerAgentCommands", () => {
  it("registers the five commands exactly once via the builtin aggregator", async () => {
    const services = await setup();
    registerBuiltinCommands(services, { toggleSidebar: vi.fn() });
    const ids = services.commands.listCommands().map((c) => c.id);
    for (const id of IDS) expect(ids.filter((i) => i === id).length).toBe(1);
    expect(ids.filter((i) => i.startsWith("agent:")).sort()).toEqual([...IDS].sort());
  });

  it("control center is unavailable without a mounted modal, and triggers the event when mounted", async () => {
    const services = await setup();
    registerAgentCommands(services);
    const cmd = services.commands.listCommands().find((c) => c.id === "agent:open-control-center")!;
    expect(cmd.checkCallback?.(true)).toBe(false);
    const fn = vi.fn();
    const ref = uiBus.on("openAgentCenter", fn);
    expect(cmd.checkCallback?.(true)).toBe(true);
    cmd.checkCallback?.(false);
    expect(fn).toHaveBeenCalledTimes(1);
    uiBus.offref(ref);
  });

  it("show-lint persists ui:agent-tab and reveals the Agent panel", async () => {
    const services = await setup();
    const set = vi.fn().mockResolvedValue(undefined);
    registerAgentCommands(services, { state: { get: vi.fn(), set } as never });
    const fn = vi.fn();
    const ref = uiBus.on("openAgentPanel", fn);
    services.commands.listCommands().find((c) => c.id === "agent:show-lint")!.callback?.();
    await new Promise((r) => setTimeout(r, 0));
    expect(set).toHaveBeenCalledWith("ui:agent-tab", "lint");
    expect(fn).toHaveBeenCalledWith("lint");
    uiBus.offref(ref);
  });
});
