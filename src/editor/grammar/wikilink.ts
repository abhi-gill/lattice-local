// [[wikilink]] / ![[embed]] inline parser (SPEC c). Same-line scan only; the scan stops at the next
// `[`, `]`, or line break, so total work stays linear even for pathological input (T-01-34).
import { styleTags } from "@lezer/highlight";
import type { InlineContext, MarkdownConfig } from "@lezer/markdown";
import { grammarTags as t } from "./tags";

const BANG = 33;
const LBRACKET = 91;
const RBRACKET = 93;
const LF = 10;
const CR = 13;
const PIPE = 124;
const BACKSLASH = 92;

function parseWikilink(cx: InlineContext, next: number, pos: number): number {
  if (next !== BANG && next !== LBRACKET) return -1;
  const text = cx.text;
  const rel = pos - cx.offset;
  const embed = next === BANG;
  const open = embed ? rel + 1 : rel;
  if (text.charCodeAt(open) !== LBRACKET || text.charCodeAt(open + 1) !== LBRACKET) return -1;
  const bodyStart = open + 2;
  let i = bodyStart;
  let sep = -1;
  for (; i < text.length; i++) {
    const c = text.charCodeAt(i);
    if (c === LF || c === CR || c === LBRACKET) return -1;
    if (c === PIPE && sep < 0) sep = i;
    if (c === RBRACKET) {
      if (text.charCodeAt(i + 1) !== RBRACKET) return -1;
      break;
    }
  }
  if (i >= text.length) return -1;
  // A table-escaped separator `\|` belongs to the separator, not the target.
  const sepStart = sep >= 0 && text.charCodeAt(sep - 1) === BACKSLASH && sep - 1 >= bodyStart ? sep - 1 : sep;
  const targetEnd = sep >= 0 ? sepStart : i;
  if (text.slice(bodyStart, targetEnd).trim() === "") return -1;
  const abs = (r: number) => cx.offset + r;
  const children = [cx.elt("WikilinkMark", abs(rel), abs(bodyStart))];
  children.push(cx.elt("WikilinkTarget", abs(bodyStart), abs(targetEnd)));
  if (sep >= 0) {
    children.push(cx.elt("WikilinkSeparator", abs(sepStart), abs(sep + 1)));
    if (sep + 1 < i) children.push(cx.elt("WikilinkAlias", abs(sep + 1), abs(i)));
  }
  children.push(cx.elt("WikilinkMark", abs(i), abs(i + 2)));
  return cx.addElement(cx.elt(embed ? "Embed" : "Wikilink", abs(rel), abs(i + 2), children));
}

export const Wikilink: MarkdownConfig = {
  defineNodes: ["Wikilink", "WikilinkMark", "WikilinkTarget", "WikilinkSeparator", "WikilinkAlias", "Embed"],
  parseInline: [{ name: "Wikilink", parse: parseWikilink, before: "Link" }],
  props: [
    styleTags({
      Wikilink: t.wikilink,
      Embed: t.embed,
      WikilinkMark: t.wikilinkMark,
      WikilinkSeparator: t.wikilinkMark,
      WikilinkTarget: t.wikilinkTarget,
      WikilinkAlias: t.wikilinkAlias,
    }),
  ],
};
