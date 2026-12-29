// Per-vault Brain UI state: which brain is active and the read scope. UI KV only (D-07): Rust never reads these keys.
// Actions must call captureTarget()/captureScope() at submit time and carry the result in a closure, so that
// switching the active brain afterwards cannot retarget an in-flight action.
import { beginBrainOAuth, cancelBrainOAuth, getBrainCapabilities, listBrains, onBrainAuth, onBrainCapabilitiesChanged, onBrainHealth } from "../../ipc/brain";
import type { AuthPhase, BrainHealth, BrainSummary, CapabilityProfile, Health } from "../../ipc/brain-types";
import type { StateKV } from "../explorer/tree-model";
import { sortBrains } from "./brain-model";

export interface BrainScope {
  mode: "one" | "selected";
  ids: string[];
}

export interface BrainTarget {
  readonly brainId: string;
  readonly brainName: string;
}

export const activeKey = (vaultId: string) => `ui:brain:active:${vaultId}`;
export const scopeKey = (vaultId: string) => `ui:brain:scope:${vaultId}`;

type Listener = () => void;

export class BrainStore {
  brains: BrainSummary[] = [];
  health: Record<string, Health> = {};
  caps: Record<string, CapabilityProfile> = {};
  /** brainId -> latest sign-in phase word (nothing else from the event is kept). Terminal words (success/failed/cancelled) stay until the next sign-in starts. */
  authPhase: Record<string, AuthPhase> = {};
  activeId: string | null = null;
  scope: BrainScope = { mode: "one", ids: [] };

  private listeners = new Set<Listener>();
  private unlistens: Array<() => void> = [];
  private disposed = false;

  constructor(
    private readonly state: StateKV,
    private readonly vaultId: string,
  ) {}

  subscribe(fn: Listener): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  private emit(): void {
    for (const fn of [...this.listeners]) fn();
  }

  /** Fetch brains, restore persisted active/scope, and start listening for health and capability events. */
  async load(): Promise<void> {
    const [list, activeRaw, scopeRaw] = await Promise.all([
      listBrains(),
      this.state.get(activeKey(this.vaultId)).catch(() => null),
      this.state.get(scopeKey(this.vaultId)).catch(() => null),
    ]);
    if (this.disposed) return;
    this.brains = sortBrains(list);
    setKnownBrainCount(list.length);
    this.health = Object.fromEntries(list.map((b) => [b.id, b.health]));
    this.reconcile(activeRaw, parseScope(scopeRaw));
    this.emit();
    await this.subscribeEvents();
    void this.refreshCaps(this.activeId);
  }

  /** Re-fetch the brain list (after add/remove elsewhere). Keeps the current choice when still valid. */
  async refresh(): Promise<void> {
    const list = await listBrains();
    if (this.disposed) return;
    this.brains = sortBrains(list);
    for (const b of list) this.health[b.id] = this.health[b.id] ?? b.health;
    this.reconcile(this.activeId, this.scope);
    this.emit();
  }

  /** Re-read the list and the persisted active brain (after the connectors UI or a palette command changed them). */
  async sync(): Promise<void> {
    const [list, activeRaw] = await Promise.all([listBrains(), this.state.get(activeKey(this.vaultId)).catch(() => null)]);
    if (this.disposed) return;
    this.brains = sortBrains(list);
    this.health = { ...Object.fromEntries(list.map((b) => [b.id, b.health])), ...this.health };
    setKnownBrainCount(list.length);
    this.reconcile(activeRaw, this.scope);
    this.emit();
    void this.refreshCaps(this.activeId);
  }

  private reconcile(activeRaw: string | null, scope: BrainScope | null): void {
    const ids = new Set(this.brains.map((b) => b.id));
    const firstEnabled = this.brains.find((b) => b.enabled)?.id ?? this.brains[0]?.id ?? null;
    const prevActive = this.activeId;
    this.activeId = activeRaw && ids.has(activeRaw) ? activeRaw : firstEnabled;
    const selected = (scope?.ids ?? []).filter((id) => ids.has(id));
    this.scope = scope?.mode === "selected" && selected.length > 0 ? { mode: "selected", ids: selected } : { mode: "one", ids: this.activeId ? [this.activeId] : [] };
    if (this.scope.mode === "one") this.scope.ids = this.activeId ? [this.activeId] : [];
    if (this.activeId !== prevActive) void this.persist();
  }

  private async subscribeEvents(): Promise<void> {
    const add = (p: Promise<() => void>) =>
      p.then((u) => {
        if (this.disposed) u();
        else this.unlistens.push(u);
      });
    await Promise.all([
      add(
        onBrainHealth((h: BrainHealth) => {
          this.health = { ...this.health, [h.brainId]: h.state };
          this.emit();
          if (h.state === "connected" && h.brainId === this.activeId) void this.refreshCaps(h.brainId);
        }),
      ),
      add(
        onBrainAuth((e) => {
          this.authPhase = { ...this.authPhase, [e.brainId]: e.phase };
          this.emit();
          if (e.phase === "success") void this.sync().catch(() => undefined);
        }),
      ),
      add(
        onBrainCapabilitiesChanged((c) => {
          void this.refreshCaps(c.brainId);
        }),
      ),
    ]);
  }

  /** Start a browser sign-in for exactly this brain (the id is captured by the caller at click time). */
  async beginSignIn(brainId: string): Promise<void> {
    await beginBrainOAuth(brainId);
  }

  async cancelSignIn(brainId: string): Promise<void> {
    await cancelBrainOAuth(brainId);
  }

  async refreshCaps(brainId: string | null): Promise<void> {
    if (!brainId) return;
    try {
      const profile = await getBrainCapabilities(brainId);
      if (this.disposed) return;
      this.caps = { ...this.caps, [brainId]: profile };
      this.emit();
    } catch {
      // Not connected yet or unknown brain: leave whatever we had.
    }
  }

  setActive(id: string): void {
    if (!this.brains.some((b) => b.id === id)) return;
    this.activeId = id;
    if (this.scope.mode === "one") this.scope = { mode: "one", ids: [id] };
    void this.persist();
    this.emit();
    void this.refreshCaps(id);
  }

  setScope(mode: "one" | "selected", ids?: string[]): void {
    if (mode === "one") {
      this.scope = { mode: "one", ids: this.activeId ? [this.activeId] : [] };
    } else {
      const known = new Set(this.brains.map((b) => b.id));
      const chosen = [...new Set(ids ?? this.scope.ids)].filter((i) => known.has(i));
      this.scope = { mode: "selected", ids: chosen.length > 0 ? chosen : this.activeId ? [this.activeId] : [] };
    }
    void this.persist();
    this.emit();
  }

  /** Resolve the active brain NOW into a frozen plain object. */
  captureTarget(): BrainTarget | null {
    const b = this.brains.find((x) => x.id === this.activeId);
    return b ? Object.freeze({ brainId: b.id, brainName: b.name }) : null;
  }

  /** Resolve the read scope NOW into an explicit id list (a fresh array). */
  captureScope(): string[] {
    if (this.scope.mode === "one") return this.activeId ? [this.activeId] : [];
    return [...this.scope.ids];
  }

  private async persist(): Promise<void> {
    try {
      if (this.activeId) await this.state.set(activeKey(this.vaultId), this.activeId);
      await this.state.set(scopeKey(this.vaultId), JSON.stringify(this.scope));
    } catch {
      // UI state is best effort.
    }
  }

  dispose(): void {
    this.disposed = true;
    for (const u of this.unlistens.splice(0)) u();
    this.listeners.clear();
  }
}

function parseScope(raw: string | null): BrainScope | null {
  if (!raw) return null;
  try {
    const v = JSON.parse(raw) as Partial<BrainScope>;
    if ((v.mode === "one" || v.mode === "selected") && Array.isArray(v.ids)) return { mode: v.mode, ids: v.ids.filter((x): x is string => typeof x === "string") };
  } catch {
    // fall through
  }
  return null;
}

let knownBrainCount = 0;
/** Synchronous hint for palette availability; refreshed whenever the brain list is read. */
export function setKnownBrainCount(n: number): void {
  knownBrainCount = n;
}
export function getKnownBrainCount(): number {
  return knownBrainCount;
}

/**
 * Palette helper: persist the next brain (in the panel's sort order) as the active one for this vault.
 * Returns the new active brain's name, or null when there are fewer than two brains.
 */
export async function cycleActiveBrain(state: StateKV, vaultId: string): Promise<string | null> {
  const list = sortBrains(await listBrains());
  setKnownBrainCount(list.length);
  if (list.length < 2) return null;
  const current = await state.get(activeKey(vaultId)).catch(() => null);
  const idx = list.findIndex((b) => b.id === current);
  const next = list[(idx + 1) % list.length]!;
  await state.set(activeKey(vaultId), next.id);
  return next.name;
}

export function createBrainStore(state: StateKV, vaultId: string): BrainStore {
  return new BrainStore(state, vaultId);
}
