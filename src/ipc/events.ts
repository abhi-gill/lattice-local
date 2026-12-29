import { listen } from "@tauri-apps/api/event";
import type { FileChangedBatch, IndexChanged, IndexReady } from "./types";
import type { SyncEvent } from "./sync";

type Unlisten = () => void;

/** Phase 3 auth (03-16): OAuth/OIDC sign-in progress. Carries ONLY a provider id and a phase word
 *  (started|waiting|success|failed|cancelled) — never a URL, code, state, token or subject (D-13). */
export interface AuthPhaseEvent {
  provider_id: string;
  phase: string;
}

function sub<T>(name: string, handler: (payload: T) => void): Promise<Unlisten> {
  return listen<T>(name, (e) => handler(e.payload));
}

export function onFileChanged(handler: (p: FileChangedBatch) => void): Promise<Unlisten> {
  return sub("vault:file-changed", handler);
}

export function onUpdateProgress(handler: (p: { chunk: number; total: number | null }) => void): Promise<Unlisten> {
  return sub("update:progress", handler);
}

export function onUpdateState(handler: (p: { state: string }) => void): Promise<Unlisten> {
  return sub("update:state", handler);
}

export function onAppError(handler: (p: { message: string }) => void): Promise<Unlisten> {
  return sub("app:error", handler);
}

export function onIndexChanged(handler: (p: IndexChanged) => void): Promise<Unlisten> {
  return sub("index:changed", handler);
}

export function onIndexReady(handler: (p: IndexReady) => void): Promise<Unlisten> {
  return sub("index:ready", handler);
}

/** Phase 3 sync (03-16): the background auto-sync `SyncEvent` stream (start/progress/conflict/done).
 *  Secret-free — only counts, opaque file ids and client-side display paths (D-05/D-06/D-13). */
export function onSyncEvent(handler: (p: SyncEvent) => void): Promise<Unlisten> {
  return sub("sync:event", handler);
}

/** Phase 3 auth (03-16): OAuth/OIDC sign-in phase words only (never a secret). */
export function onAuthPhase(handler: (p: AuthPhaseEvent) => void): Promise<Unlisten> {
  return sub("auth:phase", handler);
}
