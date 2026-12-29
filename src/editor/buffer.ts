// The ONLY bridge between a NoteRead and an EditorState (EDIT-02, lossless save core).
//
// Invariants:
//  - A leading BOM is stripped into BufferMeta on open and restored on save.
//  - CRLF files get EditorState.lineSeparator("\r\n"); "mixed"/"cr" files open read-only.
//  - Serialization is (BOM) + state.sliceDoc() and NOTHING else: no trim, no newline fixing.
//  - The whole-document string getter on Text always joins with LF, so it must never be used
//    for saving. sliceDoc joins with state.lineBreak, which honors CRLF.
import { EditorState, type Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

// Structural subset of the IPC NoteRead/Eol types, declared locally so this layer has no IPC import.
export type Eol = "lf" | "crlf" | "cr" | "mixed";
export interface NoteRead {
  text: string;
  sha256: string;
  eol: Eol;
  bom: boolean;
  finalNewline: boolean;
}

const BOM = "﻿";

export interface BufferMeta {
  path: string;
  bom: boolean;
  eol: Eol;
  readOnly: boolean;
  readOnlyReason: string | null;
  /** Exact on-disk text, including BOM. */
  savedText: string;
  lastSha: string;
}

/** Text to place in a document: BOM stripped (when the file has one). */
export function docTextFromDisk(text: string, meta: Pick<BufferMeta, "bom">): string {
  return meta.bom && text.startsWith(BOM) ? text.slice(1) : text;
}

export function openBuffer(
  path: string,
  note: NoteRead,
  extensions: Extension[] = [],
): { state: EditorState; meta: BufferMeta } {
  const readOnly = note.eol === "mixed" || note.eol === "cr";
  const meta: BufferMeta = {
    path,
    bom: note.bom,
    eol: note.eol,
    readOnly,
    readOnlyReason: note.eol === "mixed" ? "mixed line endings" : note.eol === "cr" ? "cr line endings" : null,
    savedText: note.text,
    lastSha: note.sha256,
  };
  const exts: Extension[] = [...extensions];
  if (note.eol === "crlf") exts.push(EditorState.lineSeparator.of("\r\n"));
  if (readOnly) exts.push(EditorState.readOnly.of(true), EditorView.editable.of(false));
  const state = EditorState.create({ doc: docTextFromDisk(note.text, meta), extensions: exts });
  return { state, meta };
}

/**
 * Exact text to write to disk. Read-only buffers have no write path, so they return the
 * original bytes untouched.
 */
export function serialize(state: EditorState, meta: BufferMeta): string {
  if (meta.readOnly) return meta.savedText;
  return (meta.bom ? BOM : "") + state.sliceDoc();
}

export function isDirty(state: EditorState, meta: BufferMeta): boolean {
  if (meta.readOnly) return false;
  return serialize(state, meta) !== meta.savedText;
}
