// Extension points for the Agent panel: later plans add Board / Jobs / Lint without touching the store.
import type { Component } from "svelte";
import type { Services } from "../app/services";
import type { AgentSource, AgentStore } from "./store.svelte";

export interface AgentTabProps {
  services: Services;
  store: AgentStore;
  /** Open a vault file (validated and existence-checked). `line` is 1-based. */
  openPath(path: string, line?: number): void;
}

export interface AgentTabDef {
  id: string;
  title: string;
  order: number;
  component: Component<AgentTabProps>;
}

const tabs = new Map<string, AgentTabDef>();
const sources = new Map<string, AgentSource>();

/** Register (or replace, by id) an Agent sub-tab. */
export function registerAgentTab(def: AgentTabDef): void {
  tabs.set(def.id, def);
}

export function getAgentTabs(): AgentTabDef[] {
  return [...tabs.values()].sort((a, b) => a.order - b.order);
}

export function clearAgentTabs(): void {
  tabs.clear();
  sources.clear();
}

/** Register (or replace, by id) a data source the AgentStore keeps fresh. */
export function registerAgentSource<T>(src: AgentSource<T>): void {
  sources.set(src.id, src as AgentSource);
}

export function listAgentSources(): AgentSource[] {
  return [...sources.values()];
}
