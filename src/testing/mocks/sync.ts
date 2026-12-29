// Test-only mock of the 12 sync_* commands (03-04, D-03). Every command name has a handler; secret-like
// args (passphrase/kit/password/value) are redacted before a call is recorded. 03-17 fills the behaviors
// with an in-memory sync model so the sync UI (SyncStatus/ConflictList/ProviderSettings/RecoveryKit) is
// driveable under vitest + Playwright without any real net/crypto/keychain — mirroring the Rust managers
// (commands-down / events-up): the webview only ever sees status, counts, phase words and the show-once
// RecoveryKit ciphertext (D-08). No token/key is ever handed back.
import type {
  ConflictEntry,
  E2eStatus,
  RecoveryKit,
  SyncEvent,
  SyncProviderConfig,
  SyncProviderSummary,
  SyncRunReport,
  SyncStatus,
} from "../../ipc/sync";
import { SYNC_COMMANDS } from "../../ipc/sync";
import { emitEvent, endChannel, registerMockCommand, sendChannelMessage, type MockHandler } from "../mock-ipc";

/** Argument names that could carry a secret; redacted before a call is recorded. */
const SECRET_ARGS = new Set(["passphrase", "kit", "password", "value"]);
const DROPPED = "<dropped>";

export interface SyncMockState {
  /** Every received call; secret-like args are replaced with "<dropped>". */
  calls: Array<{ name: string; args: Record<string, unknown> }>;
  status: SyncStatus;
  providers: SyncProviderSummary[];
  conflicts: ConflictEntry[];
  e2e: E2eStatus;
  /** How many times sync_e2e_enable was called (the kit is minted fresh each time, shown once by the UI). */
  enableCount: number;
  /** When true, the next sync_now surfaces one conflict (emitted + added to the list). Reset after use. */
  nextSyncConflict: boolean;
  /** Internal id counters. */
  nextProviderId: number;
  nextConflictId: number;
}

function initialState(): SyncMockState {
  return {
    calls: [],
    status: { running: false, provider_id: null, last_sync: null, pending: 0, conflicts: 0 },
    providers: [],
    conflicts: [],
    e2e: { enabled: false, locked: false, device_enrolled: false },
    enableCount: 0,
    nextSyncConflict: false,
    nextProviderId: 1,
    nextConflictId: 1,
  };
}

export const syncMock: SyncMockState = initialState();

export function resetSyncMock(): void {
  Object.assign(syncMock, initialState());
}

/** Seed a configured provider (e.g. a custom backend or git remote) before the UI loads. */
export function seedSyncProvider(p: Partial<SyncProviderSummary> & Pick<SyncProviderSummary, "name" | "kind">): SyncProviderSummary {
  const summary: SyncProviderSummary = {
    id: p.id ?? `prov-${syncMock.nextProviderId++}`,
    name: p.name,
    kind: p.kind,
    endpoint: p.endpoint ?? null,
    is_default: p.is_default ?? syncMock.providers.length === 0,
  };
  syncMock.providers.push(summary);
  if (summary.is_default) syncMock.status.provider_id = summary.id;
  return summary;
}

/** Arm the next sync_now to surface a conflict (used by e2e/vitest to make a conflict row appear). */
export function armSyncConflict(): void {
  syncMock.nextSyncConflict = true;
}

function addConflict(): ConflictEntry {
  const entry: ConflictEntry = {
    file_id: `fid-${syncMock.nextConflictId}`,
    path: `Notes/Note (conflict device-b 2026-10-26T12:0${syncMock.nextConflictId}:00Z).md`,
    device: "device-b",
    detected_at: `2026-10-26T12:0${syncMock.nextConflictId}:00Z`,
  };
  syncMock.nextConflictId++;
  syncMock.conflicts.push(entry);
  syncMock.status.conflicts = syncMock.conflicts.length;
  return entry;
}

/** D-08: a passphrase-wrapped age identity (ciphertext). The passphrase rides in the header so the owner
 *  can write it down once; `wrapped_identity` is bytes, never a bare key. The literal "AGE-SECRET-KEY"
 *  never appears (a new-device recover unwraps it Rust-side). Minted fresh each enable. */
function mintRecoveryKit(): RecoveryKit {
  const n = syncMock.enableCount;
  return {
    header: `age-recovery-v1\npassphrase: recall-ember-${n}-lattice-7f3a92\nStore this now. It will NOT be shown again.`,
    wrapped_identity: Array.from({ length: 48 }, (_v, i) => (i * 7 + n) % 256),
  };
}

const behaviors: Partial<Record<(typeof SYNC_COMMANDS)[number], MockHandler>> = {
  sync_status: () => ({ ...syncMock.status }),
  sync_provider_list: () => syncMock.providers.map((p) => ({ ...p })),
  sync_provider_set: (args) => {
    const cfg = args.config as SyncProviderConfig;
    let summary: SyncProviderSummary;
    if (cfg.id) {
      const existing = syncMock.providers.find((p) => p.id === cfg.id);
      if (!existing) throw `[sync/unknown_provider] ${cfg.id}`;
      existing.name = cfg.name;
      existing.kind = cfg.kind;
      existing.endpoint = cfg.endpoint;
      summary = existing;
    } else {
      summary = { id: `prov-${syncMock.nextProviderId++}`, name: cfg.name, kind: cfg.kind, endpoint: cfg.endpoint, is_default: false };
      syncMock.providers.push(summary);
    }
    if (cfg.make_default || syncMock.providers.length === 1) {
      for (const p of syncMock.providers) p.is_default = p.id === summary.id;
      summary.is_default = true;
      syncMock.status.provider_id = summary.id;
    }
    return { ...summary };
  },
  sync_provider_remove: (args) => {
    const id = String(args.providerId);
    syncMock.providers = syncMock.providers.filter((p) => p.id !== id);
    if (syncMock.status.provider_id === id) syncMock.status.provider_id = syncMock.providers[0]?.id ?? null;
    return undefined;
  },
  sync_start: () => {
    syncMock.status.running = true;
    return undefined;
  },
  sync_pause: () => {
    syncMock.status.running = false;
    return undefined;
  },
  sync_now: async (args) => {
    const channel = args.onEvent;
    const withConflict = syncMock.nextSyncConflict;
    syncMock.nextSyncConflict = false;
    const emit = (ev: SyncEvent) => {
      // Mirror the real split: the per-call Channel AND the app-wide `sync:event` stream carry the exact
      // same secret-free shape (counts, opaque file ids, client-side display paths) — D-05/D-06/D-13.
      sendChannelMessage(channel, ev);
      void emitEvent("sync:event", ev);
    };
    emit({ kind: "start", total: 2 });
    emit({ kind: "progress", done: 1, total: 2 });
    if (withConflict) {
      const c = addConflict();
      emit({ kind: "conflict", file_id: c.file_id, path: c.path });
    }
    emit({ kind: "progress", done: 2, total: 2 });
    const report: SyncRunReport = { pushed: 1, pulled: 1, conflicts: withConflict ? 1 : 0, deleted: 0 };
    emit({ kind: "done", report });
    endChannel(channel);
    syncMock.status.last_sync = "2026-10-26T12:00:00Z";
    syncMock.status.pending = 0;
    syncMock.status.conflicts = syncMock.conflicts.length;
    return report;
  },
  sync_conflicts_list: () => syncMock.conflicts.map((c) => ({ ...c })),
  sync_e2e_enable: () => {
    syncMock.enableCount++;
    syncMock.e2e = { enabled: true, locked: false, device_enrolled: true };
    return mintRecoveryKit();
  },
  sync_e2e_status: () => ({ ...syncMock.e2e }),
  sync_recover: (args) => {
    // kit + passphrase are params only (redacted on receipt); a non-empty passphrase unwraps on a new device.
    if (!args.passphrase) throw "[sync/invalid_passphrase]";
    syncMock.e2e = { enabled: true, locked: false, device_enrolled: true };
    return undefined;
  },
  sync_device_enroll: () => {
    syncMock.e2e.device_enrolled = true;
    return undefined;
  },
};

function redact(args: Record<string, unknown>): Record<string, unknown> {
  return Object.fromEntries(Object.entries(args).map(([k, v]) => [k, SECRET_ARGS.has(k) ? DROPPED : v]));
}

export const syncMockHandlers: Record<string, MockHandler> = {};

for (const name of SYNC_COMMANDS) {
  const impl = behaviors[name];
  const handler: MockHandler = (args) => {
    syncMock.calls.push({ name, args: redact(args) });
    if (!impl) throw `[sync/not_implemented] ${name}`;
    return impl(args);
  };
  syncMockHandlers[name] = handler;
  registerMockCommand(name, handler);
}
