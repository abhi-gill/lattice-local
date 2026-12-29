// App-wide sync UI state (SYNC-01..04). A single store feeds the chrome status indicator AND the Sync
// settings panel. It talks to the sync subsystem ONLY through the typed `sync_*` ipc wrappers and the
// secret-free `sync:event` stream (D-05/D-06/D-13): net, crypto and the keychain all stay in the Rust
// SyncManager. The show-once RecoveryKit (D-08) is returned by enableE2e() straight to the caller and is
// NEVER retained here — see the `// never stored` note on enableE2e.
import {
  enableSyncE2e,
  enrollSyncDevice,
  listSyncConflicts,
  listSyncProviders,
  pauseSync,
  recoverSync,
  removeSyncProvider,
  setSyncProvider,
  startSync,
  syncE2eStatus,
  syncNow,
  syncStatus,
  type ConflictEntry,
  type E2eStatus,
  type RecoveryKit,
  type SyncEvent,
  type SyncProviderConfig,
  type SyncProviderSummary,
  type SyncRunReport,
  type SyncStatus,
} from "../../ipc/sync";
import { onSyncEvent } from "../../ipc/events";

/** The compact chrome phase. `converged` is a transient "just synced clean" surfaced as idle in the dot. */
export type SyncPhase = "idle" | "syncing" | "conflict" | "offline" | "error";

type Listener = () => void;

export class SyncStore {
  status: SyncStatus | null = null;
  providers: SyncProviderSummary[] = [];
  conflicts: ConflictEntry[] = [];
  e2e: E2eStatus | null = null;
  phase: SyncPhase = "idle";
  /** Set true after a sync pass finishes with no conflicts; shown as "Converged" in the status view. */
  converged = false;
  progress: { done: number; total: number } | null = null;
  lastReport: SyncRunReport | null = null;
  error: string | null = null;

  private listeners = new Set<Listener>();
  private unlistens: Array<() => void> = [];
  private disposed = false;
  private loaded = false;
  private loading: Promise<void> | null = null;

  subscribe(fn: Listener): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  private emit(): void {
    for (const fn of [...this.listeners]) fn();
  }

  /** Idempotent: first call fetches status/providers/conflicts/e2e and subscribes to `sync:event`. */
  async load(): Promise<void> {
    if (this.loaded) return;
    if (this.loading) return this.loading;
    this.loading = (async () => {
      await this.refresh();
      await this.subscribeEvents();
      this.loaded = true;
    })();
    return this.loading;
  }

  async refresh(): Promise<void> {
    try {
      const [status, providers, conflicts, e2e] = await Promise.all([syncStatus(), listSyncProviders(), listSyncConflicts(), syncE2eStatus()]);
      if (this.disposed) return;
      this.status = status;
      this.providers = providers;
      this.conflicts = conflicts;
      this.e2e = e2e;
      if (conflicts.length > 0) this.phase = "conflict";
      this.error = null;
    } catch (e) {
      this.error = String(e);
    }
    this.emit();
  }

  private async subscribeEvents(): Promise<void> {
    const u = await onSyncEvent((ev) => this.onEvent(ev));
    if (this.disposed) u();
    else this.unlistens.push(u);
  }

  /** Fold one SyncEvent into the UI phase/progress. Conflicts re-fetch the authoritative list (no dupes). */
  private onEvent(ev: SyncEvent): void {
    switch (ev.kind) {
      case "start":
        this.phase = "syncing";
        this.converged = false;
        this.progress = { done: 0, total: ev.total };
        break;
      case "progress":
        this.phase = "syncing";
        this.progress = { done: ev.done, total: ev.total };
        break;
      case "conflict":
        this.phase = "conflict";
        void listSyncConflicts()
          .then((list) => {
            if (this.disposed) return;
            this.conflicts = list;
            if (this.status) this.status.conflicts = list.length;
            this.emit();
          })
          .catch(() => undefined);
        break;
      case "done":
        this.lastReport = ev.report;
        this.progress = null;
        this.converged = ev.report.conflicts === 0 && this.conflicts.length === 0;
        this.phase = this.conflicts.length > 0 ? "conflict" : "idle";
        break;
    }
    this.emit();
  }

  /** Run one sync pass; progress streams live over the pass Channel (and the app-wide stream). */
  async runSyncNow(): Promise<void> {
    this.error = null;
    this.phase = "syncing";
    this.converged = false;
    this.emit();
    try {
      const report = await syncNow((ev) => this.onEvent(ev));
      this.lastReport = report;
      await this.refresh();
    } catch (e) {
      this.phase = "error";
      this.error = String(e);
      this.emit();
    }
  }

  async setProvider(config: SyncProviderConfig): Promise<void> {
    await setSyncProvider(config);
    await this.refresh();
  }

  async removeProvider(id: string): Promise<void> {
    await removeSyncProvider(id);
    await this.refresh();
  }

  async start(): Promise<void> {
    await startSync();
    await this.refresh();
  }

  async pause(): Promise<void> {
    await pauseSync();
    await this.refresh();
  }

  /** Enable E2E and hand the show-once RecoveryKit straight to the caller. The kit is NEVER stored on this
   *  store (D-08 / threat T-03-17-2) — the component displays it once and drops it. */
  async enableE2e(): Promise<RecoveryKit> {
    const kit = await enableSyncE2e();
    await this.refresh();
    return kit; // never stored
  }

  async recover(kit: string, passphrase: string): Promise<void> {
    await recoverSync(kit, passphrase);
    await this.refresh();
  }

  async enrollDevice(): Promise<void> {
    await enrollSyncDevice();
    await this.refresh();
  }

  dispose(): void {
    this.disposed = true;
    for (const u of this.unlistens.splice(0)) u();
    this.listeners.clear();
  }
}

let singleton: SyncStore | null = null;

/** The app-wide sync store, created on first use (chrome indicator + Sync settings share it). */
export function getSyncStore(): SyncStore {
  singleton ??= new SyncStore();
  return singleton;
}

/** Test-only: drop the singleton so each test starts clean. */
export function __resetSyncStore(): void {
  singleton?.dispose();
  singleton = null;
}
