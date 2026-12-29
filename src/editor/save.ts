// SaveController: autosave + conflict state machine for one open buffer (EDIT-02).
//
// Invariants:
//  - A write is only ever issued when serialize(state) differs from meta.savedText, so
//    opening, tab switching and reloading never write.
//  - Every write carries the last known sha as the base; a stale base surfaces as `conflict`
//    and is NEVER retried or overwritten automatically. keepMine() is the explicit override.
//  - Error state keeps the message only, never note text.
//  - No tauri or ipc-layer imports: all I/O is injected so this is unit-testable and reusable.
import { Transaction, type EditorState, type TransactionSpec } from "@codemirror/state";
import { docTextFromDisk, isDirty, serialize, type BufferMeta, type NoteRead } from "./buffer";

export type SaveState = "clean" | "dirty" | "saving" | "conflict" | "error" | "readonly";

export interface SaveDeps {
  write(path: string, text: string, baseSha: string): Promise<{ sha256: string; wrote: boolean }>;
  read(path: string): Promise<NoteRead>;
  create(path: string, text: string): Promise<{ sha256: string }>;
  setTimer(fn: () => void, ms: number): unknown;
  clearTimer(handle: unknown): void;
}

export interface SaveControllerOptions {
  getState: () => EditorState;
  dispatch: (tr: TransactionSpec) => void;
  meta: BufferMeta;
  deps: SaveDeps;
  debounceMs?: number;
}

const STALE_MARKER = "changed on disk";

function messageOf(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return "save failed";
}

export class SaveController {
  private readonly opts: SaveControllerOptions;
  private readonly meta: BufferMeta;
  private readonly deps: SaveDeps;
  private readonly debounceMs: number;
  private current: SaveState;
  private timer: unknown = null;
  private inflight: Promise<void> | null = null;
  private listeners = new Set<(s: SaveState, detail: string | null) => void>();
  private errorMessage: string | null = null;

  constructor(opts: SaveControllerOptions) {
    this.opts = opts;
    this.meta = opts.meta;
    this.deps = opts.deps;
    this.debounceMs = opts.debounceMs ?? 2000;
    this.current = opts.meta.readOnly ? "readonly" : "clean";
  }

  get state(): SaveState {
    return this.current;
  }

  /** Message of the last non-conflict failure (never note text). */
  get error(): string | null {
    return this.errorMessage;
  }

  onChange(cb: (s: SaveState, detail: string | null) => void): () => void {
    this.listeners.add(cb);
    return () => this.listeners.delete(cb);
  }

  private set(next: SaveState): void {
    if (next === this.current) return;
    this.current = next;
    for (const cb of [...this.listeners]) cb(next, this.errorMessage);
  }

  private dirty(): boolean {
    return isDirty(this.opts.getState(), this.meta);
  }

  private cancelTimer(): void {
    if (this.timer !== null) {
      this.deps.clearTimer(this.timer);
      this.timer = null;
    }
  }

  private schedule(): void {
    this.cancelTimer();
    this.timer = this.deps.setTimer(() => {
      this.timer = null;
      void this.save();
    }, this.debounceMs);
  }

  /** Call from an EditorView updateListener on `update.docChanged` only. */
  notifyDocChanged(): void {
    if (this.current === "readonly" || this.current === "conflict") return;
    if (this.current === "saving") return; // re-evaluated when the in-flight save settles
    if (this.dirty()) {
      this.set("dirty");
      this.schedule();
    } else {
      this.cancelTimer();
      this.set("clean");
    }
  }

  private async save(): Promise<void> {
    if (this.current === "readonly" || this.current === "conflict") return;
    if (this.inflight) return;
    this.cancelTimer();
    const text = serialize(this.opts.getState(), this.meta);
    if (text === this.meta.savedText) {
      this.set("clean");
      return;
    }
    this.errorMessage = null;
    this.set("saving");
    this.inflight = (async () => {
      try {
        const res = await this.deps.write(this.meta.path, text, this.meta.lastSha);
        this.meta.lastSha = res.sha256;
        this.meta.savedText = text;
        this.settle();
      } catch (e) {
        const msg = messageOf(e);
        if (msg.includes(STALE_MARKER)) {
          this.set("conflict");
        } else {
          this.errorMessage = msg;
          this.current = "dirty"; // force a transition notification carrying the message
          this.set("error");
        }
      } finally {
        this.inflight = null;
      }
    })();
    await this.inflight;
  }

  /** After a successful save: edits made during the write leave us dirty and reschedule. */
  private settle(): void {
    if (this.dirty()) {
      this.set("dirty");
      this.schedule();
    } else {
      this.set("clean");
    }
  }

  /** Save immediately (tab close / blur / beforeunload). */
  async flush(): Promise<void> {
    this.cancelTimer();
    if (this.current === "readonly" || this.current === "conflict") return;
    if (this.inflight) await this.inflight;
    if (this.current === "dirty" || this.current === "error") await this.save();
  }

  /** The file changed on disk (watcher event). Never writes. */
  async onExternalChange(): Promise<void> {
    if (this.current === "readonly" || this.current === "conflict") return;
    const note = await this.deps.read(this.meta.path);
    if (note.sha256 === this.meta.lastSha) return;
    if (this.current === "clean" && !this.dirty()) {
      this.applyDisk(note);
    } else {
      this.cancelTimer();
      this.set("conflict");
    }
  }

  private applyDisk(note: NoteRead): void {
    this.cancelTimer();
    this.meta.bom = note.bom;
    this.meta.savedText = note.text;
    this.meta.lastSha = note.sha256;
    const state = this.opts.getState();
    const insert = docTextFromDisk(note.text, this.meta);
    const head = Math.min(state.selection.main.head, state.toText(insert).length);
    this.opts.dispatch({
      changes: { from: 0, to: state.doc.length, insert },
      selection: { anchor: head },
      annotations: [Transaction.addToHistory.of(false), Transaction.userEvent.of("external")],
    });
    this.errorMessage = null;
    this.set("clean");
  }

  /** Discard local edits and take the disk version. */
  async reloadFromDisk(): Promise<void> {
    if (this.current === "readonly") return;
    const note = await this.deps.read(this.meta.path);
    this.applyDisk(note);
  }

  /** Explicit user override: adopt the current disk sha as base, then write local text. */
  async keepMine(): Promise<void> {
    if (this.current !== "conflict") return;
    const note = await this.deps.read(this.meta.path);
    this.meta.lastSha = note.sha256;
    this.meta.savedText = note.text;
    this.current = "dirty";
    await this.save();
  }

  /** Save local text to a new path; the original buffer stays in conflict. */
  async saveAsCopy(newPath: string): Promise<{ sha256: string }> {
    return this.deps.create(newPath, serialize(this.opts.getState(), this.meta));
  }

  dispose(): void {
    this.cancelTimer();
    this.listeners.clear();
  }
}
