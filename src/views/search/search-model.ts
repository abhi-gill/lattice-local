// NAV-05 search panel model: debounced query -> streamed Rust search, stale-event filtering, per-file grouping.
// Plain class (no Svelte) so it is testable with fake timers and a fake backend.
import type { SearchEvent, SearchFileResult, SearchMatch, SearchOptions } from "../../ipc/types";

export const DEBOUNCE_MS = 250;
export const MAX_RESULTS = 5000;

export type SearchStatus = "idle" | "searching" | "done" | "error" | "truncated";

export interface SearchDeps {
  start: (query: string, options: SearchOptions, onEvent: (e: SearchEvent) => void) => Promise<number>;
  cancel: (id: number) => Promise<void>;
  debounceMs?: number;
}

export interface Segment {
  text: string;
  match: boolean;
}

/** Split `preview` around the match (`col`/`len` are UTF-16 units into `preview`). Text only, never markup. */
export function highlightSegments(preview: string, col: number, len: number): Segment[] {
  const start = Math.min(Math.max(col, 0), preview.length);
  const end = Math.min(start + Math.max(len, 0), preview.length);
  if (end <= start) return [{ text: preview, match: false }];
  const out: Segment[] = [];
  if (start > 0) out.push({ text: preview.slice(0, start), match: false });
  out.push({ text: preview.slice(start, end), match: true });
  if (end < preview.length) out.push({ text: preview.slice(end), match: false });
  return out;
}

/**
 * Column of the match inside the full editor line. The preview may be a window of a long line, so locate
 * it in the line; fall back to the preview column when the line changed since indexing.
 */
export function lineColumn(lineText: string, match: Pick<SearchMatch, "col" | "preview">): number {
  const at = lineText.indexOf(match.preview);
  return (at >= 0 ? at : 0) + match.col;
}

/** Message only: drops the `invalid argument:` prefix Rust adds, never a stack. */
export function errorMessage(err: unknown): string {
  const raw = typeof err === "string" ? err : err instanceof Error ? err.message : "Search failed";
  return raw.replace(/^invalid argument:\s*/i, "");
}

export class SearchModel {
  query = "";
  matchCase = false;
  regex = false;
  results: SearchFileResult[] = [];
  status: SearchStatus = "idle";
  error = "";
  files = 0;
  matches = 0;
  /** Paths of collapsed groups (kept here so they survive re-renders). */
  collapsed = new Set<string>();

  private readonly deps: SearchDeps;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private activeId: number | null = null;
  /** Bumped per run; anything from an older run is ignored. */
  private generation = 0;
  private listeners = new Set<() => void>();

  constructor(deps: SearchDeps) {
    this.deps = deps;
  }

  subscribe(fn: () => void): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  private emit(): void {
    for (const fn of this.listeners) fn();
  }

  setQuery(q: string): void {
    this.query = q;
    this.clearTimer();
    if (q.trim() === "") {
      this.generation++;
      this.cancelActive();
      this.reset("idle");
      this.emit();
      return;
    }
    this.timer = setTimeout(() => {
      this.timer = null;
      void this.run();
    }, this.deps.debounceMs ?? DEBOUNCE_MS);
  }

  setMatchCase(v: boolean): void {
    this.matchCase = v;
    this.rerun();
  }

  setRegex(v: boolean): void {
    this.regex = v;
    this.rerun();
  }

  toggleGroup(path: string): void {
    if (!this.collapsed.delete(path)) this.collapsed.add(path);
    this.emit();
  }

  /** Run now instead of waiting for the debounce (toggles, Enter). */
  rerun(): void {
    this.clearTimer();
    void this.run();
  }

  dispose(): void {
    this.clearTimer();
    this.generation++;
    this.cancelActive();
    this.listeners.clear();
  }

  summary(): string {
    if (this.status === "idle" || this.status === "error") return "";
    if (this.status === "searching" && this.matches === 0) return "Searching...";
    if (this.status === "truncated") return `Showing the first ${this.matches} results`;
    return `${this.matches} ${this.matches === 1 ? "result" : "results"} in ${this.files} ${this.files === 1 ? "file" : "files"}`;
  }

  private clearTimer(): void {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
  }

  private cancelActive(): void {
    if (this.activeId === null) return;
    const id = this.activeId;
    this.activeId = null;
    void this.deps.cancel(id).catch(() => undefined);
  }

  private reset(status: SearchStatus): void {
    this.results = [];
    this.files = 0;
    this.matches = 0;
    this.error = "";
    this.status = status;
  }

  private async run(): Promise<void> {
    const gen = ++this.generation;
    this.cancelActive();
    if (this.query.trim() === "") {
      this.reset("idle");
      this.emit();
      return;
    }
    this.reset("searching");
    this.emit();
    // The id is only known once Rust answers and events can arrive first: buffer until it is known.
    let myId: number | null = null;
    const early: SearchEvent[] = [];
    const handle = (e: SearchEvent): void => {
      if (gen !== this.generation) return;
      if (myId === null) early.push(e);
      else if (e.id === myId) this.apply(e);
    };
    try {
      const id = await this.deps.start(this.query, { matchCase: this.matchCase, regex: this.regex, limitMatches: MAX_RESULTS }, handle);
      if (gen !== this.generation) {
        void this.deps.cancel(id).catch(() => undefined); // superseded while starting
        return;
      }
      myId = id;
      this.activeId = id;
      for (const e of early.splice(0)) if (e.id === id) this.apply(e);
    } catch (err) {
      if (gen !== this.generation) return;
      this.reset("error");
      this.error = errorMessage(err);
      this.emit();
    }
  }

  private apply(e: SearchEvent): void {
    if (e.kind === "batch") {
      for (const r of e.results) {
        this.results.push(r);
        this.files += 1;
        this.matches += r.matches.length;
      }
      this.results.sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
    } else {
      this.activeId = null;
      if (e.cancelled) return;
      this.files = e.files;
      this.matches = e.matches;
      this.status = e.truncated ? "truncated" : "done";
    }
    this.emit();
  }
}
