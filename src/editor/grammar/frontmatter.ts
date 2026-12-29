// YAML frontmatter as one opaque block node (SPEC g): line 1 is exactly `---` and a later line is
// exactly `---` or `...`. The content is never parsed as Markdown.
import { styleTags } from "@lezer/highlight";
import type { BlockContext, Line, MarkdownConfig } from "@lezer/markdown";
import { grammarTags as t } from "./tags";

// @lezer/markdown does not expose the Input publicly but BlockContext holds it; we need arbitrary
// lookahead to decide "closed or not" before consuming any line.
interface InputLike {
  length: number;
  read(from: number, to: number): string;
}

const FENCE_SCAN_CHUNK = 64 * 1024;

/** Offset where the closing-fence line starts, searching from `from`, or -1. */
function findClose(input: InputLike, from: number): number {
  let lineStart = from;
  let carry = "";
  let chunkStart = from;
  while (chunkStart < input.length) {
    const end = Math.min(input.length, chunkStart + FENCE_SCAN_CHUNK);
    const buf = carry + input.read(chunkStart, end);
    const bufStart = chunkStart - carry.length;
    let i = 0;
    for (;;) {
      const nl = buf.indexOf("\n", i);
      if (nl < 0) break;
      let line = buf.slice(i, nl);
      if (line.endsWith("\r")) line = line.slice(0, -1);
      if (line === "---" || line === "...") return bufStart + i;
      i = nl + 1;
    }
    carry = buf.slice(i);
    lineStart = bufStart + i;
    chunkStart = end;
  }
  const last = carry.endsWith("\r") ? carry.slice(0, -1) : carry;
  if (last === "---" || last === "...") return lineStart;
  return -1;
}

function parseFrontmatter(cx: BlockContext, line: Line): boolean {
  if (cx.lineStart !== 0) return false;
  const first = line.text.endsWith("\r") ? line.text.slice(0, -1) : line.text;
  if (first !== "---") return false;
  const input = (cx as unknown as { input?: InputLike }).input;
  if (!input) return false;
  const openEnd = first.length;
  const brk = input.read(openEnd, openEnd + 2);
  const contentFrom = openEnd + (brk.startsWith("\r\n") ? 2 : brk.startsWith("\n") || brk.startsWith("\r") ? 1 : 0);
  if (contentFrom === openEnd) return false; // fence is the last line: nothing can close it
  const closeStart = findClose(input, contentFrom);
  if (closeStart < 0) return false;
  const closeLine = input.read(closeStart, Math.min(input.length, closeStart + 5));
  const closeLen = closeLine.startsWith("---") || closeLine.startsWith("...") ? 3 : 0;
  // Content excludes the line break before the closing fence (LF or CRLF).
  let cTo = closeStart;
  if (cTo > contentFrom) cTo -= input.read(cTo - 2, cTo) === "\r\n" ? 2 : 1;
  const children = [cx.elt("FrontmatterMark", 0, openEnd)];
  if (cTo > contentFrom) children.push(cx.elt("FrontmatterContent", contentFrom, cTo));
  children.push(cx.elt("FrontmatterMark", closeStart, closeStart + closeLen));
  while (cx.lineStart < closeStart && cx.nextLine()) {
    /* consume content lines */
  }
  // Now on the closing fence line.
  cx.addElement(cx.elt("Frontmatter", 0, closeStart + closeLen, children));
  cx.nextLine();
  return true;
}

export const Frontmatter: MarkdownConfig = {
  defineNodes: [{ name: "Frontmatter", block: true }, "FrontmatterMark", "FrontmatterContent"],
  parseBlock: [{ name: "Frontmatter", parse: parseFrontmatter, before: "HorizontalRule" }],
  props: [styleTags({ Frontmatter: t.frontmatter, FrontmatterMark: t.frontmatterMark })],
};
