// Range-splice property operations (EDIT-03, L-02). Each returns a CM6 ChangeSpec that touches only
// the bytes of one property. The parsed yaml Document is NEVER serialised back; only a FRESH
// Document built from the new value is stringified, and every inserted string is rebuilt from "\n"
// pieces joined with state.lineBreak (CM6 splits `insert` by the configured lineSeparator only).
import type { ChangeSpec, EditorState } from "@codemirror/state";
import { Document, Scalar } from "yaml";
import { parseProperties } from "./locate";
import type { PropertyEntry, PropertyValue } from "./types";

const OPTS = { lineWidth: 0, flowCollectionPadding: false } as const;

function isBlockValue(v: PropertyValue): boolean {
  if (Array.isArray(v)) return v.length > 0;
  return v !== null && typeof v === "object" && Object.keys(v).length > 0;
}

/** Serialise a value (without trailing newline) as "\n"-separated text. */
function serialize(value: PropertyValue, opts: { flow?: boolean; quote?: "single" | "double" } = {}): string {
  let fresh: Document;
  if (typeof value === "string") {
    const s = new Scalar(value);
    if (value.includes("\n") || value.includes("\r")) s.type = "QUOTE_DOUBLE";
    else if (opts.quote === "single") s.type = "QUOTE_SINGLE";
    else if (opts.quote === "double") s.type = "QUOTE_DOUBLE";
    fresh = new Document(s);
  } else {
    fresh = new Document(value);
    if (opts.flow && Array.isArray(value) && fresh.contents) {
      (fresh.contents as { flow?: boolean }).flow = true;
    }
  }
  return fresh.toString(OPTS).replace(/\n$/, "");
}

/** `key: value` (block collections on following lines, 2-space indent) as "\n"-text. */
function serializePair(key: string, value: PropertyValue): string {
  const fresh = new Document({ [key]: value });
  return fresh.toString(OPTS).replace(/\n$/, "");
}

function joinLb(state: EditorState, text: string): string {
  return text.split("\n").join(state.lineBreak);
}

function columnOf(state: EditorState, pos: number): number {
  const line = state.doc.lineAt(pos);
  return pos - line.from;
}

function find(state: EditorState, key: string) {
  const p = parseProperties(state);
  if (p.status === "ok") return { p, entry: p.entries.find((e) => e.key === key) ?? null };
  return { p, entry: null as PropertyEntry | null };
}

export function setProperty(state: EditorState, key: string, value: PropertyValue): ChangeSpec | null {
  const { p, entry } = find(state, key);
  if (p.status === "invalid") return null;
  if (!entry) return addProperty(state, key, value);
  // Setting a property to the value it already holds is a no-op: re-serialising would rewrite
  // block scalars (`|`, `>`), quoting and flow style that the user never changed (EDIT-02/03).
  if (entry.kind !== "date-like" && JSON.stringify(entry.value) === JSON.stringify(value)) return null;
  const [vFrom, vTo] = entry.valueRange;
  const keyEnd = entry.keyRange[1];
  const newBlock = isBlockValue(value) && !(Array.isArray(value) && entry.flow);
  const flow = Array.isArray(value) && entry.flow === true;
  const quote = entry.quote;
  if (newBlock) {
    const sameBlockSeq = entry.block && entry.kind === "list" && Array.isArray(value);
    const indent = sameBlockSeq ? columnOf(state, vFrom) : 2;
    const body = serialize(value)
      .split("\n")
      .map((l) => " ".repeat(indent) + l)
      .join("\n");
    if (sameBlockSeq) {
      return { from: vFrom, to: vTo, insert: joinLb(state, body.slice(indent)) };
    }
    return { from: keyEnd + (state.sliceDoc(keyEnd, keyEnd + 1) === ":" ? 1 : 0), to: vTo, insert: joinLb(state, "\n" + body) };
  }
  const text = serialize(value, { flow, quote });
  if (entry.block) {
    // collapsing a block collection into an inline value: rewrite from after the colon
    const colon = state.sliceDoc(keyEnd, keyEnd + 1) === ":" ? keyEnd + 1 : keyEnd;
    return { from: colon, to: vTo, insert: joinLb(state, " " + text) };
  }
  if (vFrom === vTo) {
    // absent value (`key:`): insert after the colon
    return { from: vTo, to: vTo, insert: joinLb(state, " " + text) };
  }
  if (state.sliceDoc(vFrom, vTo) === text) return null;
  return { from: vFrom, to: vTo, insert: joinLb(state, text) };
}

export function addProperty(state: EditorState, key: string, value: PropertyValue): ChangeSpec | null {
  const { p, entry } = find(state, key);
  if (p.status === "invalid") return null;
  if (entry) return setProperty(state, key, value);
  const pair = joinLb(state, serializePair(key, value));
  if (p.status === "none") {
    const fence = "---" + state.lineBreak;
    return { from: 0, to: 0, insert: fence + pair + state.lineBreak + fence };
  }
  return { from: p.range.closeFrom, to: p.range.closeFrom, insert: pair + state.lineBreak };
}

export function deleteProperty(state: EditorState, key: string): ChangeSpec | null {
  const { entry } = find(state, key);
  if (!entry) return null;
  const doc = state.doc;
  const first = doc.lineAt(entry.keyRange[0]);
  const last = doc.lineAt(Math.max(entry.valueRange[1], entry.keyRange[1]));
  // A comment line directly above the key stays (policy A10, fixtures/yaml-edit-corpus/README.md).
  const to = Math.min(doc.length, last.to + 1);
  return { from: first.from, to };
}
