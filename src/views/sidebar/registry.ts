// Sidebar view registry: features register a panel for the left or right sidebar; the shell renders them as tabs.
import type { Component } from "svelte";
import type { Services } from "../../app/services";
import type { StateKV } from "../explorer/tree-model";

export type SidebarSide = "left" | "right";

/** Props every sidebar panel component receives. */
export interface SidebarPanelProps {
  services: Services;
  vaultId: string;
  state: StateKV;
}

export interface SidebarViewDef {
  id: string;
  title: string;
  side: SidebarSide;
  order?: number;
  icon?: string;
  component: Component<SidebarPanelProps>;
}

const views = new Map<string, SidebarViewDef>();

/** Register (or replace, by id) a sidebar panel. */
export function registerSidebarView(def: SidebarViewDef): void {
  views.set(def.id, def);
}

/** Panels of one side ordered by `order` (default 100), then registration order. */
export function getSidebarViews(side: SidebarSide): SidebarViewDef[] {
  return [...views.values()]
    .map((v, i) => ({ v, i }))
    .filter(({ v }) => v.side === side)
    .sort((a, b) => (a.v.order ?? 100) - (b.v.order ?? 100) || a.i - b.i)
    .map(({ v }) => v);
}

/** Test helper. */
export function clearSidebarViews(): void {
  views.clear();
}
