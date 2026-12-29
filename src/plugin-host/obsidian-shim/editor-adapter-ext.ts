// Full Obsidian `Editor` adapter (05-12): the ~17 methods curated plugins call that the Phase-1
// `CMEditorAdapter` (src/editor/editor-adapter.ts, ~13 methods) does not yet cover. Kept as a
// subclass so the Phase-1 adapter stays the lean core and the plugin-facing surface is additive.
//
// Imports the editor's OWN @codemirror modules (Pitfall 2 — the single deduped instance), so
// EditorSelection / commands operate on the same classes the live editor uses.
import { indentLess, indentMore, insertNewlineAndIndent, moveLineDown, moveLineUp, redo, undo } from "@codemirror/commands";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { CMEditorAdapter, type EditorPosition } from "../../editor/editor-adapter";

/** Obsidian's `{ anchor, head }` selection shape, in 0-based line/ch positions. */
export interface EditorSelectionPair {
  anchor: EditorPosition;
  head: EditorPosition;
}

/** Obsidian `EditorChange`. */
export interface EditorChange {
  from: EditorPosition;
  to?: EditorPosition;
  text: string;
}

/** Obsidian `EditorTransaction`. */
export interface EditorTransaction {
  changes?: EditorChange[];
  selection?: { anchor: EditorPosition; head?: EditorPosition };
  replaceSelection?: string;
}

/** Obsidian `{ top, left }` scroll info. */
export interface ScrollInfo {
  top: number;
  left: number;
}

type EditorCommand = (view: EditorView) => boolean;

/** The subset of Obsidian/CodeMirror command names curated plugins invoke via `editor.exec(...)`. */
const EXEC_COMMANDS: Record<string, EditorCommand> = {
  indentMore,
  indentLess,
  newlineAndIndent: insertNewlineAndIndent,
  swapLineUp: moveLineUp,
  swapLineDown: moveLineDown,
  goUp: moveLineUp,
  goDown: moveLineDown,
};

export class FullCMEditorAdapter extends CMEditorAdapter {
  /** CM5-compat: `editor.getDoc()` historically returned a Doc with the same methods — we ARE it. */
  getDoc(): this {
    return this;
  }

  /** The raw CodeMirror 6 EditorView (Obsidian exposes `editor.cm`). */
  get cm(): EditorView {
    return this.view;
  }

  setLine(n: number, text: string): void {
    const doc = this.view.state.doc;
    if (n < 0 || n >= doc.lines) return;
    const line = doc.line(n + 1);
    this.view.dispatch({ changes: { from: line.from, to: line.to, insert: text } });
  }

  listSelections(): EditorSelectionPair[] {
    return this.view.state.selection.ranges.map((r) => ({
      anchor: this.offsetToPos(r.anchor),
      head: this.offsetToPos(r.head),
    }));
  }

  setSelection(anchor: EditorPosition, head?: EditorPosition): void {
    const a = this.posToOffset(anchor);
    const h = head ? this.posToOffset(head) : a;
    this.view.dispatch({ selection: EditorSelection.range(a, h) });
  }

  setSelections(ranges: EditorSelectionPair[]): void {
    if (ranges.length === 0) return;
    const sel = EditorSelection.create(ranges.map((r) => EditorSelection.range(this.posToOffset(r.anchor), this.posToOffset(r.head))));
    this.view.dispatch({ selection: sel });
  }

  focus(): void {
    this.view.focus();
  }

  blur(): void {
    this.view.contentDOM.blur();
  }

  hasFocus(): boolean {
    return this.view.hasFocus;
  }

  getScrollInfo(): ScrollInfo {
    const sc = this.view.scrollDOM;
    return { top: sc.scrollTop, left: sc.scrollLeft };
  }

  scrollTo(x?: number | null, y?: number | null): void {
    const sc = this.view.scrollDOM;
    if (typeof x === "number") sc.scrollLeft = x;
    if (typeof y === "number") sc.scrollTop = y;
  }

  scrollIntoView(range: { from: EditorPosition; to: EditorPosition }, _center?: boolean): void {
    void _center;
    const from = this.posToOffset(range.from);
    this.view.dispatch({ effects: EditorView.scrollIntoView(from, { y: "center" }) });
  }

  undo(): void {
    undo(this.view);
  }

  redo(): void {
    redo(this.view);
  }

  /** Run a named CodeMirror command. Unknown names are ignored (parity: Obsidian no-ops unknowns). */
  exec(command: string): void {
    EXEC_COMMANDS[command]?.(this.view);
  }

  /** Apply an Obsidian `EditorTransaction` (changes, then selection / replaceSelection). */
  transaction(tx: EditorTransaction): void {
    if (tx.replaceSelection !== undefined) {
      this.view.dispatch(this.view.state.replaceSelection(tx.replaceSelection));
    }
    if (tx.changes && tx.changes.length > 0) {
      const changes = tx.changes.map((c) => {
        const from = this.posToOffset(c.from);
        const to = c.to ? this.posToOffset(c.to) : from;
        return { from: Math.min(from, to), to: Math.max(from, to), insert: c.text };
      });
      this.view.dispatch({ changes });
    }
    if (tx.selection) {
      const a = this.posToOffset(tx.selection.anchor);
      const h = tx.selection.head ? this.posToOffset(tx.selection.head) : a;
      this.view.dispatch({ selection: EditorSelection.range(a, h) });
    }
  }

  /** The word range at a position, or null (Obsidian `wordAt`). */
  wordAt(pos: EditorPosition): { from: EditorPosition; to: EditorPosition } | null {
    const offset = this.posToOffset(pos);
    const range = this.view.state.wordAt(offset);
    if (!range) return null;
    return { from: this.offsetToPos(range.from), to: this.offsetToPos(range.to) };
  }

  /** CM6 remeasures automatically; `refresh` schedules a measure for CM5-era plugins that call it. */
  refresh(): void {
    this.view.requestMeasure();
  }
}
