// AgentStore: live, debounced, read-only refresh of agent-dashboard data sources.
// Reads go through vault.rawRead only (the vault text cache goes stale after external edits). On a failed
// load the last good data is kept; errors are generic strings and nothing is ever logged.
import type { Services } from "../app/services";
import type { EventRef } from "../model/events";
import type { Vault } from "../model/Vault";
import { vaultIO, type AgentIO } from "./io";

export interface AgentSource<T = unknown> {
  id: string;
  interested(path: string): boolean;
  /** `now` is an optional injectable clock (default: real time) so time-relative sources can be tested deterministically. */
  load(io: AgentIO, prev: T | undefined, now?: Date): Promise<T>;
}

export interface SourceState<T = unknown> {
  status: "loading" | "ready" | "error";
  data?: T;
  error?: string;
  updating: boolean;
  loadedAt?: number;
}

export const GENERIC_ERROR = "could not read agent files";
export const DEBOUNCE_MS = 150;

type StoreVault = Pick<Vault, "on" | "offref" | "rawRead" | "getFiles">;

export class AgentStore {
  entries = $state<Record<string, SourceState>>({});

  private sources: AgentSource[] = [];
  private refs: EventRef[] = [];
  private pending: string[] = [];
  private timer: ReturnType<typeof setTimeout> | null = null;
  private started = false;
  private running: Record<string, Promise<void> | undefined> = {};
  private dirty: Record<string, boolean> = {};
  private readonly io: AgentIO;

  constructor(
    private readonly vault: StoreVault,
    private readonly debounceMs: number = DEBOUNCE_MS,
  ) {
    this.io = vaultIO(vault);
  }

  /** Register a source (idempotent by id). If already started it loads immediately. */
  attach(source: AgentSource): void {
    if (this.sources.some((s) => s.id === source.id)) return;
    this.sources.push(source);
    this.entries[source.id] = { status: "loading", updating: false };
    if (this.started) void this.run(source);
  }

  get<T = unknown>(id: string): SourceState<T> | undefined {
    return this.entries[id] as SourceState<T> | undefined;
  }

  /** Publish externally computed data (lazy sources such as Lint run on demand, not in load()). */
  set<T = unknown>(id: string, data: T): void {
    if (!this.sources.some((s) => s.id === id)) return;
    this.entries[id] = { status: "ready", data, updating: false, loadedAt: Date.now() };
  }

  start(): void {
    if (this.started) return;
    this.started = true;
    const note = (path: unknown, old?: unknown) => {
      if (typeof path === "string") this.pending.push(path);
      if (typeof old === "string") this.pending.push(old);
      this.schedule();
    };
    this.refs = [
      this.vault.on("create", (f: { path: string }) => note(f?.path)),
      this.vault.on("modify", (f: { path: string }) => note(f?.path)),
      this.vault.on("delete", (f: { path: string }) => note(f?.path)),
      this.vault.on("rename", (f: { path: string }, oldPath: string) => note(f?.path, oldPath)),
    ];
    for (const s of this.sources) void this.run(s);
  }

  /** Manual refresh of one source or all of them (no debounce). */
  refresh(id?: string): Promise<void> {
    const targets = id ? this.sources.filter((s) => s.id === id) : this.sources;
    return Promise.all(targets.map((s) => this.run(s))).then(() => undefined);
  }

  dispose(): void {
    for (const r of this.refs) this.vault.offref(r);
    this.refs = [];
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    this.pending = [];
    this.started = false;
  }

  private schedule(): void {
    if (this.timer) clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      this.timer = null;
      const paths = this.pending;
      this.pending = [];
      for (const s of this.sources) {
        if (paths.some((p) => s.interested(p))) void this.run(s);
      }
    }, this.debounceMs);
  }

  /** Serialized per source: a request arriving mid-load schedules exactly one re-run. */
  private run(source: AgentSource): Promise<void> {
    const inflight = this.running[source.id];
    if (inflight) {
      this.dirty[source.id] = true;
      return inflight;
    }
    const p = (async () => {
      do {
        this.dirty[source.id] = false;
        await this.loadOnce(source);
      } while (this.dirty[source.id]);
    })().finally(() => {
      this.running[source.id] = undefined;
    });
    this.running[source.id] = p;
    return p;
  }

  private async loadOnce(source: AgentSource): Promise<void> {
    const prev = this.entries[source.id] ?? { status: "loading", updating: false };
    this.entries[source.id] = { ...prev, updating: true };
    try {
      const data = await source.load(this.io, prev.data);
      this.entries[source.id] = { status: "ready", data, updating: false, loadedAt: Date.now() };
    } catch {
      const had = prev.data !== undefined;
      this.entries[source.id] = {
        status: had ? "ready" : "error",
        ...(had ? { data: prev.data } : {}),
        error: GENERIC_ERROR,
        updating: false,
        ...(prev.loadedAt !== undefined ? { loadedAt: prev.loadedAt } : {}),
      };
    }
  }
}

const stores = new WeakMap<object, AgentStore>();

export function getAgentStore(services: Pick<Services, "vault">): AgentStore {
  let s = stores.get(services.vault);
  if (!s) {
    s = new AgentStore(services.vault);
    stores.set(services.vault, s);
  }
  return s;
}
