// Agent palette commands (AGNT-01..03). UI-only: they open views or re-run the read-only lint. No default hotkeys.
import type { Services } from "../app/services";
import { uiBus, uiHasListener } from "../app/ui-bus";
import type { StateKV } from "../views/explorer/tree-model";
import { vaultIO } from "./io";
import { lintSource, runLint } from "./okf/lint-source";
import { getAgentStore } from "./store.svelte";

export interface AgentCommandOptions {
  /** App KV used to persist the selected Agent sub-tab (`ui:agent-tab`). */
  state?: StateKV;
}

export function registerAgentCommands(services: Services, opts: AgentCommandOptions = {}): void {
  const { commands } = services;
  commands.addCommand({
    id: "agent:open-control-center",
    name: "Agent: open control center",
    // Unavailable until the modal is mounted.
    checkCallback: (checking) => {
      if (!uiHasListener("openAgentCenter")) return false;
      if (!checking) uiBus.trigger("openAgentCenter");
      return true;
    },
  });
  const show = (id: string, name: string, tab: string) =>
    commands.addCommand({
      id,
      name,
      callback: () => {
        const reveal = () => uiBus.trigger("openAgentPanel", tab);
        if (!opts.state) return reveal();
        void opts.state
          .set("ui:agent-tab", tab)
          .catch(() => undefined)
          .then(reveal);
      },
    });
  show("agent:show-board", "Agent: show board", "board");
  show("agent:show-jobs", "Agent: show jobs", "jobs");
  show("agent:show-lint", "Agent: show lint", "lint");
  commands.addCommand({
    id: "agent:rerun-lint",
    name: "Agent: re-run lint",
    callback: () => {
      const store = getAgentStore(services);
      store.attach(lintSource);
      void runLint(store, vaultIO(services.vault)).catch(() => undefined);
    },
  });
}
