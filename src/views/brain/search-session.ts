// One streamed fan-out read (search or recall) over explicit brain ids. The caller resolves the ids at submit
// time (BrainStore.captureScope) and passes them in; this module never looks at the active brain, so a later
// switch cannot retarget a running search. Events are reduced into per-brain status plus an RRF-merged row list.
import { cancelBrainSearch, recallBrains, searchBrains } from "../../ipc/brain";
import { parseBrainError, type BrainItem, type BrainSearchEvent } from "../../ipc/brain-types";
import { mergeResults, type MergedRow } from "./merge";

export type BrainRunStatus = "pending" | "ok" | "stale" | "degraded" | "error" | "cancelled";

export interface PerBrain {
  name: string;
  status: BrainRunStatus;
  error?: string;
}

export interface SessionState {
  running: boolean;
  query: string;
  perBrain: Map<string, PerBrain>;
  rows: MergedRow[];
  /** Numeric search id once known (adopted from the first start event or the command result). */
  searchId: number | null;
  /** Set when the command itself was refused (unknown brain, bad query). */
  error: string | null;
}

export interface SessionDeps {
  search(ids: string[], q: string, limit: number, on: (e: BrainSearchEvent) => void): Promise<number>;
  cancel(searchId: number): Promise<void>;
  nameOf(brainId: string): string;
}

export function defaultDeps(kind: "search" | "recall", nameOf: (id: string) => string): SessionDeps {
  return { search: kind === "search" ? searchBrains : recallBrains, cancel: cancelBrainSearch, nameOf };
}

/** Map a brainDone event to a status. Exported for the mapping-table test. */
export function mapBrainDone(e: Extract<BrainSearchEvent, { kind: "brainDone" }>): { status: BrainRunStatus; error?: string } {
  if (e.ok) return { status: e.stale ? "stale" : e.degraded ? "degraded" : "ok" };
  const err = e.error ?? "";
  if (/\[brain\/cancelled\]/.test(err)) return { status: "cancelled" };
  return { status: "error", error: errorLabel(err) };
}

function errorLabel(raw: string): string {
  const p = parseBrainError(raw);
  return p.code === "unknown_error" ? "failed" : p.code.replace(/_/g, " ");
}

interface Run {
  seq: number;
  eventId: string | null;
  rowsBy: Map<string, BrainItem[]>;
  cancelRequested: boolean;
  /** Cancelled or superseded: later events are dropped. */
  closed: boolean;
  cancelSent: boolean;
}

type Listener = () => void;

export class SearchSession {
  state: SessionState = { running: false, query: "", perBrain: new Map(), rows: [], searchId: null, error: null };
  private seq = 0;
  private current: Run | null = null;
  private listeners = new Set<Listener>();
  private disposed = false;

  constructor(
    readonly kind: "search" | "recall",
    private readonly deps: SessionDeps,
  ) {}

  subscribe(fn: Listener): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  private emit(): void {
    for (const fn of [...this.listeners]) fn();
  }

  /** Start a run over exactly `brainIds` (already resolved by the caller). Cancels any previous run. */
  async run(query: string, brainIds: string[], limit = 20): Promise<void> {
    this.abandon();
    const ids = [...new Set(brainIds)];
    const run: Run = { seq: ++this.seq, eventId: null, rowsBy: new Map(), cancelRequested: false, closed: false, cancelSent: false };
    this.current = run;
    this.state = {
      running: true,
      query,
      perBrain: new Map(ids.map((id) => [id, { name: this.deps.nameOf(id), status: "pending" as BrainRunStatus }])),
      rows: [],
      searchId: null,
      error: null,
    };
    this.emit();
    try {
      const sid = await this.deps.search(ids, query, limit, (e) => this.onEvent(run, e));
      // A cancel issued before the command returned could not name the id yet; send it now.
      if (run.cancelRequested && !run.cancelSent) void this.deps.cancel(sid).catch(() => undefined);
      if (this.current !== run) return;
      this.state.searchId = this.state.searchId ?? sid;
      this.emit();
    } catch (e) {
      if (this.current !== run) return;
      this.state.running = false;
      this.state.error = parseBrainError(e).message || "search failed";
      this.emit();
    }
  }

  private onEvent(run: Run, e: BrainSearchEvent): void {
    if (this.disposed || this.current !== run || run.closed) return;
    // Adopt the stream id from the first start event; anything with another id is not ours.
    if (run.eventId === null) {
      if (e.kind !== "start") return;
      run.eventId = e.id;
      const n = Number(e.id);
      if (Number.isFinite(n)) this.state.searchId = n;
    } else if (e.id !== run.eventId) return;

    switch (e.kind) {
      case "start": {
        const cur = this.state.perBrain.get(e.brainId);
        this.state.perBrain.set(e.brainId, { name: cur?.name ?? this.deps.nameOf(e.brainId), status: "pending" });
        break;
      }
      case "batch": {
        const list = run.rowsBy.get(e.brainId) ?? [];
        run.rowsBy.set(e.brainId, [...list, ...e.items]);
        this.state.rows = mergeResults(run.rowsBy);
        break;
      }
      case "brainDone": {
        const cur = this.state.perBrain.get(e.brainId);
        const m = mapBrainDone(e);
        this.state.perBrain.set(e.brainId, { name: cur?.name ?? this.deps.nameOf(e.brainId), status: m.status, error: m.error });
        break;
      }
      case "done":
        this.state.running = false;
        break;
    }
    this.emit();
  }

  /** Stop the current run (if any); outstanding brains are shown as cancelled and later events are ignored. */
  cancel(): void {
    const run = this.current;
    if (!run || !this.state.running) return;
    this.finishCancelled(run);
    this.emit();
  }

  private finishCancelled(run: Run): void {
    run.cancelRequested = true;
    run.closed = true;
    if (this.state.searchId !== null) {
      run.cancelSent = true;
      void this.deps.cancel(this.state.searchId).catch(() => undefined);
    }
    for (const [id, p] of this.state.perBrain) if (p.status === "pending") this.state.perBrain.set(id, { ...p, status: "cancelled" });
    this.state.running = false;
  }

  private abandon(): void {
    const prev = this.current;
    if (prev && this.state.running) this.finishCancelled(prev);
    this.current = null;
  }

  dispose(): void {
    this.disposed = true;
    this.abandon();
    this.listeners.clear();
  }
}

export function createSearchSession(kind: "search" | "recall", deps: SessionDeps): SearchSession {
  return new SearchSession(kind, deps);
}
