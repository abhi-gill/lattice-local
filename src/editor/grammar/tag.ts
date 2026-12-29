// #tag inline parser (SPEC d). Charset [\p{L}\p{N}_\-/], at least one non-digit, boundary rule on the
// preceding character. `# Title` never reaches here (ATX heading), link destinations/URLs are consumed
// by their own parsers first.
import { styleTags } from "@lezer/highlight";
import type { InlineContext, MarkdownConfig } from "@lezer/markdown";
import { grammarTags as t } from "./tags";

const HASH = 35;
const RUN = /[\p{L}\p{N}_\-/]+/uy;
const BLOCKED_BEFORE = /[\p{L}\p{N}_/#&]/u;
const HAS_NON_DIGIT = /[^\p{N}]/u;

function parseTag(cx: InlineContext, next: number, pos: number): number {
  if (next !== HASH) return -1;
  const text = cx.text;
  const rel = pos - cx.offset;
  if (rel > 0) {
    let prev = text.charAt(rel - 1);
    const code = prev.charCodeAt(0);
    if (code >= 0xdc00 && code <= 0xdfff && rel > 1) prev = text.slice(rel - 2, rel);
    if (BLOCKED_BEFORE.test(prev)) return -1;
  }
  RUN.lastIndex = rel + 1;
  const m = RUN.exec(text);
  if (!m || !HAS_NON_DIGIT.test(m[0])) return -1;
  return cx.addElement(cx.elt("Tag", pos, pos + 1 + m[0].length));
}

export const Tag: MarkdownConfig = {
  defineNodes: ["Tag"],
  parseInline: [{ name: "Tag", parse: parseTag }],
  props: [styleTags({ Tag: t.tag })],
};
