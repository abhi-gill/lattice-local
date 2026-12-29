// Locate the frontmatter block and the yaml nodes inside it (EDIT-03, L-02).
//
// `yaml` is used ONLY to find `node.range` offsets. The parsed Document is never serialised back
// (measured non-byte-stable); edits are range splices built in ops.ts.
import type { EditorState } from "@codemirror/state";
import { isAlias, isMap, isScalar, isSeq, parseDocument, visit, type Node } from "yaml";
import type { FrontmatterRange, ParsedProperties, PropertyEntry, PropertyKind } from "./types";

/** Frontmatter above this size is not parsed by the panel (alias-bomb / DoS guard, T-01-53). */
export const MAX_FRONTMATTER_BYTES = 100 * 1024;
const MAX_ALIAS_COUNT = 100;
const DATE_LIKE = /^\d{4}-\d{2}-\d{2}([T ][\d:.]+(Z|[+-]\d{2}:?\d{2})?)?$/;

export function locateFrontmatter(state: EditorState): FrontmatterRange | null {
  const doc = state.doc;
  if (doc.lines < 2 || doc.line(1).text !== "---") return null;
  for (let n = 2; n <= doc.lines; n++) {
    const line = doc.line(n);
    if (line.text === "---" || line.text === "...") {
      const textFrom = doc.line(2).from;
      const textTo = n === 2 ? textFrom : line.from - 1;
      return {
        from: 0,
        to: line.to,
        textFrom,
        textTo,
        closeFrom: line.from,
        yamlText: doc.sliceString(textFrom, textTo, "\n"),
      };
    }
  }
  return null;
}

function kindOf(node: Node | null): PropertyKind {
  if (isSeq(node)) return "list";
  if (isMap(node) || isAlias(node)) return "object";
  if (!isScalar(node)) return "null";
  const v = node.value;
  if (v === null || v === undefined) return "null";
  if (typeof v === "number") return "number";
  if (typeof v === "boolean") return "boolean";
  if (typeof v === "string" && DATE_LIKE.test(v) && node.type === "PLAIN") return "date-like";
  return "string";
}

export function parseProperties(state: EditorState): ParsedProperties {
  const range = locateFrontmatter(state);
  if (!range) return { status: "none" };
  const invalid = (error: string): ParsedProperties => ({ status: "invalid", error, range });
  if (range.yamlText.length > MAX_FRONTMATTER_BYTES) {
    return invalid("Frontmatter is too large for the Properties panel");
  }
  let parsed;
  try {
    parsed = parseDocument(range.yamlText);
  } catch (e) {
    return invalid(e instanceof Error ? e.message : String(e));
  }
  if (parsed.errors.length > 0) return invalid(parsed.errors[0].message.split("\n")[0]);
  const contents = parsed.contents;
  if (contents !== null && !isMap(contents)) return invalid("Frontmatter is not a mapping");
  if (contents && contents.flow) return invalid("Flow-style frontmatter is edited as source");
  // `name: {{AGENT_SLUG}}` parses as nested flow maps; a collection used as a key marks a template placeholder.
  let placeholder = false;
  visit(parsed, {
    Pair(_k, pair) {
      if (isMap(pair.key) || isSeq(pair.key)) {
        placeholder = true;
        return visit.BREAK;
      }
      return undefined;
    },
  });
  if (placeholder) return invalid("Template placeholder or complex key");
  let js: Record<string, unknown> = {};
  try {
    js = (parsed.toJS({ maxAliasCount: MAX_ALIAS_COUNT }) ?? {}) as Record<string, unknown>;
  } catch (e) {
    return invalid(e instanceof Error ? e.message : String(e));
  }
  const entries: PropertyEntry[] = [];
  const base = range.textFrom;
  const text = range.yamlText;
  for (const pair of contents ? contents.items : []) {
    const k = pair.key;
    if (!isScalar(k) || !k.range) return invalid("Unsupported key");
    const key = String(k.value);
    const v = pair.value as Node | null;
    const vr = v?.range ?? null;
    const keyRange: [number, number] = [base + k.range[0], base + k.range[1]];
    let vFrom = vr ? vr[0] : k.range[1];
    let vTo = vr ? vr[1] : k.range[1];
    // block scalars include their final line break in the range; keep it outside the splice
    if (vTo > vFrom && text[vTo - 1] === "\n") vTo -= 1;
    if (!vr) vFrom = vTo;
    const kind = kindOf(v);
    const entry: PropertyEntry = {
      key,
      keyRange,
      valueRange: [base + vFrom, base + vTo],
      block: (isSeq(v) || isMap(v)) && !v.flow && text.slice(k.range[1], vFrom).includes("\n"),
      kind,
      value: js[key],
      raw: text.slice(vFrom, vTo),
    };
    if (isSeq(v)) entry.flow = !!v.flow;
    if (isScalar(v) && v.type === "QUOTE_SINGLE") entry.quote = "single";
    if (isScalar(v) && v.type === "QUOTE_DOUBLE") entry.quote = "double";
    entries.push(entry);
  }
  return { status: "ok", entries, range };
}
