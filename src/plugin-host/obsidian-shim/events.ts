// Obsidian-shaped `Events` base for the shim (D-01, PLGN-05).
//
// Obsidian's `Events` (on/off/offref/trigger returning an opaque `EventRef`) is already matched
// exactly by Lattice's Phase 1 `src/model/events.ts` (the Vault/MetadataCache/Workspace all extend
// it). Rather than re-derive a second emitter and risk behavioural drift, the shim re-exports that
// one class as the obsidian `Events` and adds the single integration helper the facades need:
// tagging a returned `EventRef` so `Component.registerEvent(...)` can reverse the subscription on
// unload without knowing which emitter produced it (Pattern 4 kill substrate).
import type { EventRef as ObsidianEventRef } from "obsidian";
import { Events, type EventRef as ModelEventRef } from "../../model/events";
import { EVENT_DETACH } from "./component";

export { Events };
export type { ObsidianEventRef as EventRef, ModelEventRef };

/** An emitter the shim can detach a ref from (Vault/MetadataCache both satisfy this via model Events). */
export interface Offrefable {
  offref(ref: ModelEventRef): void;
}

/**
 * Tag a model `EventRef` with the detach closure `Component.registerEvent` looks for, then hand it
 * back as the opaque obsidian `EventRef`. A facade's `on(...)` returns these so a plugin doing
 * `this.registerEvent(this.app.vault.on("modify", …))` has the subscription reversed on unload.
 */
export function detachable(emitter: Offrefable, ref: ModelEventRef): ObsidianEventRef {
  (ref as unknown as Record<PropertyKey, unknown>)[EVENT_DETACH] = () => emitter.offref(ref);
  return ref as unknown as ObsidianEventRef;
}
