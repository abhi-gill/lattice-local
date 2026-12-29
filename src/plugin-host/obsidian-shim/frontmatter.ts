// Byte-stable `fileManager.processFrontMatter` write path (05-15 Task 1, PLGN-05; 05-RESEARCH
// Pitfall "processFrontMatter range-splice"; CLAUDE.md data-safety invariant; threat T-05-15-1).
//
// THE RULE (why this file exists): editing one frontmatter key must move ONLY that key's bytes.
// Re-serialising the whole YAML block (a Document round-trip / any serialise-the-object call)
// reorders keys, drops comments and normalises quoting/whitespace — it CORRUPTS a real vault and its
// git history. So we do NOT re-serialise. We reuse the Phase-1 01-15 yaml CST locator + range-splice
// ops (`src/editor/properties/{locate,ops}.ts`), which emit a CM6 ChangeSpec touching exactly one
// property's byte range. The plugin's `fn(obj)` mutates a plain snapshot; we DIFF the mutated object
// against the original and apply one range edit PER CHANGED KEY — add, change or remove — never a
// whole-block rewrite. Key order, comments, block scalars, quoting, blank lines, unrelated keys and
// the trailing newline therefore survive byte-for-byte (proven by the golden corpus in
// frontmatter.test.ts).
//
// Malformed frontmatter (duplicate keys, flow-style, template placeholders, parse errors) is
// REFUSED with a throw rather than touched — we never range-splice bytes we could not locate safely.
import { EditorState } from "@codemirror/state";
import { parseProperties } from "../../editor/properties/locate";
import { addProperty, deleteProperty, setProperty } from "../../editor/properties/ops";
import type { PropertyValue } from "../../editor/properties/types";

const BOM = "﻿";

/** A frontmatter object as plugins see it: a plain JSON-ish map (Obsidian hands `fn` exactly this). */
export type FrontMatter = Record<string, unknown>;

/** Structural deep-equality for the diff (NO JSON serialise — keeps this file re-serialise-free). */
function deepEqual(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (a === null || b === null || typeof a !== "object" || typeof b !== "object") return false;
  if (Array.isArray(a) || Array.isArray(b)) {
    if (!Array.isArray(a) || !Array.isArray(b) || a.length !== b.length) return false;
    return a.every((v, i) => deepEqual(v, b[i]));
  }
  const ao = a as Record<string, unknown>;
  const bo = b as Record<string, unknown>;
  const ak = Object.keys(ao);
  const bk = Object.keys(bo);
  if (ak.length !== bk.length) return false;
  return ak.every((k) => Object.prototype.hasOwnProperty.call(bo, k) && deepEqual(ao[k], bo[k]));
}

/** Structured clone of a JSON-ish value (used to snapshot the object before `fn` mutates it). */
function clone<T>(v: T): T {
  if (v === null || typeof v !== "object") return v;
  if (Array.isArray(v)) return v.map(clone) as unknown as T;
  const out: Record<string, unknown> = {};
  for (const [k, val] of Object.entries(v as Record<string, unknown>)) out[k] = clone(val);
  return out as T;
}

/** Build a CM6 state over `body` with the matching line separator (so splices use the doc's EOL). */
function stateFor(body: string): EditorState {
  const crlf = body.includes("\r\n");
  const extensions = crlf ? [EditorState.lineSeparator.of("\r\n")] : [];
  return EditorState.create({ doc: body, extensions });
}

/**
 * Apply a plugin's `processFrontMatter` mutation to `data` as a BYTE-STABLE per-key range splice and
 * return the new file text. Pure (no I/O) so the golden corpus can assert byte equality directly; the
 * FileManager wraps it in `vault.process` for the sha/WriteLog write.
 *
 * Steps: snapshot the current frontmatter as a plain object (the SAME JS values the CST ops compare
 * against), let `fn` mutate a clone, diff key-by-key, and apply add/change/remove range edits only.
 */
export function editFrontMatter(data: string, fn: (frontmatter: FrontMatter) => void): string {
  const bom = data.startsWith(BOM);
  const body = bom ? data.slice(1) : data;

  let state = stateFor(body);
  const parsed = parseProperties(state);
  if (parsed.status === "invalid") {
    throw new Error(`processFrontMatter: refusing to edit malformed frontmatter (${parsed.error})`);
  }

  // Snapshot the frontmatter as the object a plugin mutates. Use the CST's own JS values so an
  // unchanged key is diff-equal and never triggers a spurious (byte-moving) re-write.
  const original: FrontMatter = {};
  if (parsed.status === "ok") {
    for (const entry of parsed.entries) original[entry.key] = entry.value;
  }
  const working = clone(original);
  fn(working);

  // A key is "present" only if it exists AND is not undefined (plugins set `obj.k = undefined` or
  // `delete obj.k` to remove a key; both must drop the line).
  const present = (obj: FrontMatter, key: string): boolean =>
    Object.prototype.hasOwnProperty.call(obj, key) && obj[key] !== undefined;
  const nextKeys = Object.keys(working).filter((k) => present(working, k));
  const prevKeys = Object.keys(original).filter((k) => present(original, k));

  // Re-parse the state after every edit so the next op sees fresh byte offsets.
  const apply = (spec: ReturnType<typeof setProperty>): void => {
    if (spec) state = state.update({ changes: spec }).state;
  };

  // 1. Removals first (keeps appended-key positions stable at the end of the block).
  for (const key of prevKeys) {
    if (!nextKeys.includes(key)) apply(deleteProperty(state, key));
  }
  // 2. Changes + additions, in the object's own key order (additions append; changes stay in place).
  for (const key of nextKeys) {
    const value = working[key] as PropertyValue;
    if (!prevKeys.includes(key)) {
      apply(addProperty(state, key, value));
    } else if (!deepEqual(original[key], working[key])) {
      apply(setProperty(state, key, value));
    }
  }

  const out = state.sliceDoc();
  return bom ? BOM + out : out;
}
