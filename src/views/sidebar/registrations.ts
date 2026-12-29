// Core sidebar panels and shell commands. Later plans append their register calls inside
// registerCoreSidebarViews (file ownership order: 18, 19, 22, 23).
import type { CommandRegistry } from "../../app/CommandRegistry";
import BacklinksView from "../backlinks/BacklinksView.svelte";
import OutgoingLinksView from "../outgoing/OutgoingLinksView.svelte";
import UnresolvedLinksView from "../unresolved/UnresolvedLinksView.svelte";
import Explorer from "../explorer/Explorer.svelte";
import OutlineView from "../outline/OutlineView.svelte";
import TagsView from "../tags/TagsView.svelte";
import BookmarksView from "../bookmarks/BookmarksView.svelte";
import BrainPanel from "../brain/BrainPanel.svelte";
import SearchView from "../search/SearchView.svelte";
import { registerAgentViews } from "../../agent/registerAgent";
import { registerSidebarView, type SidebarSide } from "./registry";

export function registerCoreSidebarViews(): void {
  registerSidebarView({ id: "file-explorer", title: "Files", side: "left", order: 0, component: Explorer });
  registerSidebarView({ id: "backlink", title: "Backlinks", side: "right", order: 10, component: BacklinksView });
  registerSidebarView({ id: "outgoing-link", title: "Outgoing links", side: "right", order: 20, component: OutgoingLinksView });
  registerSidebarView({ id: "unresolved-link", title: "Unresolved links", side: "right", order: 30, component: UnresolvedLinksView });
  registerSidebarView({ id: "tags", title: "Tags", side: "left", order: 10, component: TagsView });
  registerSidebarView({ id: "search", title: "Search", side: "left", order: 5, component: SearchView });
  registerSidebarView({ id: "bookmarks", title: "Bookmarks", side: "left", order: 20, component: BookmarksView });
  registerSidebarView({ id: "outline", title: "Outline", side: "right", order: 40, component: OutlineView });
  registerSidebarView({ id: "brain", title: "Brain", side: "right", order: 50, component: BrainPanel });
  registerAgentViews();
}

/** `app:toggle-left-sidebar` / `app:toggle-right-sidebar`; `toggle` flips the shell's collapsed state. */
export function registerSidebarCommands(commands: CommandRegistry, toggle: (side: SidebarSide) => void): void {
  commands.addCommand({ id: "app:toggle-left-sidebar", name: "Toggle left sidebar", callback: () => toggle("left") });
  commands.addCommand({ id: "app:toggle-right-sidebar", name: "Toggle right sidebar", callback: () => toggle("right") });
}
