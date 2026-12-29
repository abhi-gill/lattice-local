// Obsidian-shaped Editor adapter over a CM6 EditorView. 0-based line/ch like Obsidian.
// No `obsidian` package import: the interface is mirrored structurally.
import { EditorSelection } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";

export interface EditorPosition {
  line: number;
  ch: number;
}

export interface EditorLike {
  getValue(): string;
  setValue(text: string): void;
  getLine(line: number): string;
  lineCount(): number;
  lastLine(): number;
  getCursor(side?: "from" | "to" | "head" | "anchor"): EditorPosition;
  setCursor(pos: EditorPosition | number, ch?: number): void;
  getSelection(): string;
  somethingSelected(): boolean;
  replaceSelection(text: string): void;
  replaceRange(text: string, from: EditorPosition, to?: EditorPosition): void;
  getRange(from: EditorPosition, to: EditorPosition): string;
  posToOffset(pos: EditorPosition): number;
  offsetToPos(offset: number): EditorPosition;
}

export class CMEditorAdapter implements EditorLike {
  readonly view: EditorView;

  constructor(view: EditorView) {
    this.view = view;
  }

  /** `changes.insert` is only split by the configured lineSeparator, so normalise "\n" ourselves. */
  private norm(text: string): string {
    return text.split(/\r\n|\n/).join(this.view.state.lineBreak);
  }

  getValue(): string {
    return this.view.state.sliceDoc();
  }

  setValue(text: string): void {
    this.view.dispatch({ changes: { from: 0, to: this.view.state.doc.length, insert: this.norm(text) } });
  }

  getLine(line: number): string {
    const doc = this.view.state.doc;
    if (line < 0 || line >= doc.lines) return "";
    return doc.line(line + 1).text;
  }

  lineCount(): number {
    return this.view.state.doc.lines;
  }

  lastLine(): number {
    return this.view.state.doc.lines - 1;
  }

  getCursor(side: "from" | "to" | "head" | "anchor" = "head"): EditorPosition {
    const r = this.view.state.selection.main;
    const offset = side === "from" ? r.from : side === "to" ? r.to : side === "anchor" ? r.anchor : r.head;
    return this.offsetToPos(offset);
  }

  setCursor(pos: EditorPosition | number, ch?: number): void {
    const p = typeof pos === "number" ? { line: pos, ch: ch ?? 0 } : pos;
    this.view.dispatch({ selection: EditorSelection.cursor(this.posToOffset(p)), scrollIntoView: true });
  }

  getSelection(): string {
    const r = this.view.state.selection.main;
    return this.view.state.sliceDoc(r.from, r.to);
  }

  somethingSelected(): boolean {
    return this.view.state.selection.ranges.some((r) => !r.empty);
  }

  replaceSelection(text: string): void {
    this.view.dispatch(this.view.state.replaceSelection(this.norm(text)));
  }

  replaceRange(text: string, from: EditorPosition, to?: EditorPosition): void {
    const a = this.posToOffset(from);
    const b = to ? this.posToOffset(to) : a;
    this.view.dispatch({ changes: { from: Math.min(a, b), to: Math.max(a, b), insert: this.norm(text) } });
  }

  getRange(from: EditorPosition, to: EditorPosition): string {
    const a = this.posToOffset(from);
    const b = this.posToOffset(to);
    return this.view.state.sliceDoc(Math.min(a, b), Math.max(a, b));
  }

  posToOffset(pos: EditorPosition): number {
    const doc = this.view.state.doc;
    const lineNo = Math.min(Math.max(pos.line, 0), doc.lines - 1) + 1;
    const line = doc.line(lineNo);
    return line.from + Math.min(Math.max(pos.ch, 0), line.length);
  }

  offsetToPos(offset: number): EditorPosition {
    const doc = this.view.state.doc;
    const o = Math.min(Math.max(offset, 0), doc.length);
    const line = doc.lineAt(o);
    return { line: line.number - 1, ch: o - line.from };
  }
}
