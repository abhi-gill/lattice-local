// UI-level triggers. Commands emit here; mounted overlays (palette, switcher, search) subscribe.
// Keeps services.ts free of UI concerns.
import { Events } from "../model/events";

export type UiEvent = "openPalette" | "openSwitcher" | "openSearch" | "openBookmarks" | "openHistory" | "openConnectors" | "openRemember" | "openBrainSearch" | "brainsChanged" | "openAgentCenter" | "openAgentPanel" | "openPlugins" | "openSyncSettings" | "openAuthSettings";

export const uiBus = new Events();

/** True while some mounted component listens for the event (commands report unavailable otherwise). */
export function uiHasListener(name: UiEvent): boolean {
  return uiBus.listenerCount(name) > 0;
}
