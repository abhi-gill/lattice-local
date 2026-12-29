// Registers the Agent right-sidebar panel and its tabs/sources.
import { registerSidebarView } from "../views/sidebar/registry";
import AgentPanel from "./AgentPanel.svelte";
import BoardView from "./BoardView.svelte";
import JobsView from "./JobsView.svelte";
import LintView from "./LintView.svelte";
import { jobsSource } from "./jobs/jobs-source";
import { lintSource } from "./okf/lint-source";
import { boardSource } from "./pm/pm-source";
import { registerAgentSource, registerAgentTab } from "./tabs";

export function registerAgentViews(): void {
  registerAgentTab({ id: "board", title: "Board", order: 10, component: BoardView });
  registerAgentSource(boardSource);
  registerAgentTab({ id: "jobs", title: "Jobs", order: 20, component: JobsView });
  registerAgentSource(jobsSource);
  registerAgentTab({ id: "lint", title: "Lint", order: 30, component: LintView });
  registerAgentSource(lintSource);
  registerSidebarView({ id: "agent", title: "Agent", side: "right", order: 60, component: AgentPanel });
}
