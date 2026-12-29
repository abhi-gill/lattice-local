// NAV-12: pure model for the version-history dialog. IPC is injected so it is unit-testable; all
// strings are plain text (rendered by interpolation only).
import type { HistoryEntry } from "../../ipc/types";

export interface HistoryIpc {
  list(path: string): Promise<HistoryEntry[]>;
  read(id: number): Promise<string>;
}

export interface HistoryRow {
  id: number;
  ts: number;
  time: string;
  size: string;
}

export interface HistoryGroup {
  label: string;
  rows: HistoryRow[];
}

const pad = (n: number) => String(n).padStart(2, "0");

export function humanSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

const dayStart = (ms: number): number => {
  const d = new Date(ms);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
};

export function dayLabel(ts: number, now: number): string {
  const today = new Date(dayStart(now));
  const diffDays = Math.round((today.getTime() - dayStart(ts)) / 86_400_000);
  if (diffDays === 0) return "Today";
  if (diffDays === 1) return "Yesterday";
  const d = new Date(ts);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

export const timeLabel = (ts: number): string => {
  const d = new Date(ts);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
};

export class HistoryModel {
  entries: HistoryEntry[] = [];
  /** Set when listing failed; the dialog shows the empty state plus this note. */
  loadError: string | null = null;
  private readonly cache = new Map<number, string>();
  private readonly ipc: HistoryIpc;
  private readonly clock: () => number;

  constructor(ipc: HistoryIpc, clock: () => number = Date.now) {
    this.ipc = ipc;
    this.clock = clock;
  }

  /** History disabled/failing is not an error for the user: it simply has no versions. */
  async load(path: string): Promise<void> {
    this.cache.clear();
    this.loadError = null;
    try {
      this.entries = [...(await this.ipc.list(path))].sort((a, b) => b.ts - a.ts || b.id - a.id);
    } catch {
      this.entries = [];
      this.loadError = "Version history is unavailable.";
    }
  }

  groups(): HistoryGroup[] {
    const now = this.clock();
    const out: HistoryGroup[] = [];
    for (const e of this.entries) {
      const label = dayLabel(e.ts, now);
      let g = out[out.length - 1];
      if (!g || g.label !== label) {
        g = { label, rows: [] };
        out.push(g);
      }
      g.rows.push({ id: e.id, ts: e.ts, time: timeLabel(e.ts), size: humanSize(e.size) });
    }
    return out;
  }

  /** Flat row order, matching what groups() renders (for keyboard selection). */
  flat(): HistoryRow[] {
    return this.groups().flatMap((g) => g.rows);
  }

  /** Lazily read a version (cached per id). Throws a generic Error when it cannot be read. */
  async text(id: number): Promise<string> {
    const hit = this.cache.get(id);
    if (hit !== undefined) return hit;
    let text: string;
    try {
      text = await this.ipc.read(id);
    } catch {
      throw new Error("This version could not be read.");
    }
    this.cache.set(id, text);
    return text;
  }
}
