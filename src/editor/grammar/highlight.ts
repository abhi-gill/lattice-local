// ==highlight== inline parser, modelled on the GFM strikethrough delimiter rules.
import { styleTags } from "@lezer/highlight";
import type { InlineContext, MarkdownConfig } from "@lezer/markdown";
import { grammarTags as t } from "./tags";

const EQ = 61;
const Delim = { resolve: "Highlight", mark: "HighlightMark" };

function parseHighlight(cx: InlineContext, next: number, pos: number): number {
  if (next !== EQ || cx.char(pos + 1) !== EQ) return -1;
  if (cx.char(pos + 2) === EQ || (pos > cx.offset && cx.char(pos - 1) === EQ)) return -1;
  const before = pos > cx.offset ? cx.slice(pos - 1, pos) : "";
  const after = cx.slice(pos + 2, pos + 3);
  const spaceBefore = before === "" || /\s/.test(before);
  const spaceAfter = after === "" || /\s/.test(after);
  return cx.addDelimiter(Delim, pos, pos + 2, !spaceAfter, !spaceBefore);
}

export const Highlight: MarkdownConfig = {
  defineNodes: ["Highlight", "HighlightMark"],
  parseInline: [{ name: "Highlight", parse: parseHighlight }],
  props: [styleTags({ Highlight: t.highlight, HighlightMark: t.highlightMark })],
};
