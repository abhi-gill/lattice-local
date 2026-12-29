// Tree-based metadata extractor (CachedMetadata-shaped) implementing fixtures/grammar-golden/SPEC.md.
// All offsets/columns are UTF-16 code units. A leading BOM is kept in the text and counts as one unit
// (SPEC a); it is skipped for parsing and offsets are shifted back. The `yaml` package is used
// read-only (parseDocument -> toJS); nothing is ever serialised back (T-01-35).
import { markdownLanguage } from "@codemirror/lang-markdown";
import type { SyntaxNode } from "@lezer/common";
import type { MarkdownParser } from "@lezer/markdown";
import { parseDocument } from "yaml";
import { markdownExtensions } from "./index";

export interface Loc {
  line: number;
  col: number;
  offset: number;
}
export interface Pos {
  start: Loc;
  end: Loc;
}
export interface LinkCache {
  link: string;
  original: string;
  displayText: string;
  position: Pos;
}
export interface TagCache {
  tag: string;
  position: Pos;
}
export interface HeadingCache {
  heading: string;
  level: number;
  position: Pos;
}
export interface BlockCache {
  id: string;
  position: Pos;
}
export interface CachedMetadata {
  links: LinkCache[];
  embeds: LinkCache[];
  tags: TagCache[];
  headings: HeadingCache[];
  blocks: BlockCache[];
  frontmatterPosition: Pos | null;
  frontmatter: Record<string, unknown> | null;
  frontmatterTags: string[];
  frontmatterError: boolean;
}

const parser = (markdownLanguage.parser as MarkdownParser).configure(markdownExtensions);

const EXCLUDED = new Set([
  "FencedCode",
  "CodeBlock",
  "HTMLBlock",
  "CommentBlock",
  "ProcessingInstructionBlock",
  "InlineCode",
]);
const HEADING_DROP = new Set(["EmphasisMark", "CodeMark", "StrikethroughMark", "HighlightMark", "HeaderMark"]);
const SCHEME = /^[A-Za-z][A-Za-z0-9+.-]*:/;
const BLOCK_ID = /(?:^|\s)\^([A-Za-z0-9-]+)$/;

function lineStartsOf(text: string): number[] {
  const starts = [0];
  for (let i = text.indexOf("\n"); i >= 0; i = text.indexOf("\n", i + 1)) starts.push(i + 1);
  return starts;
}

function decode(s: string): string {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
}

function frontmatterTagsOf(data: Record<string, unknown>): string[] {
  const out: string[] = [];
  for (const key of ["tags", "tag"]) {
    const v = data[key];
    const items: unknown[] = Array.isArray(v) ? v : typeof v === "string" ? v.split(/[,\s]+/) : [];
    for (const item of items) {
      if (typeof item !== "string" && typeof item !== "number") continue;
      const tag = String(item).trim().replace(/^#/, "");
      if (tag) out.push(tag);
    }
  }
  return out;
}

export function extractMetadata(input: string): CachedMetadata {
  const bom = input.charCodeAt(0) === 0xfeff ? 1 : 0;
  const text = bom ? input.slice(1) : input;
  const starts = lineStartsOf(input);
  const loc = (rel: number): Loc => {
    const offset = rel + bom;
    let lo = 0;
    let hi = starts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (starts[mid]! <= offset) lo = mid;
      else hi = mid - 1;
    }
    return { line: lo, col: offset - starts[lo]!, offset };
  };
  const pos = (from: number, to: number): Pos => ({ start: loc(from), end: loc(to) });

  const out: CachedMetadata = {
    links: [],
    embeds: [],
    tags: [],
    headings: [],
    blocks: [],
    frontmatterPosition: null,
    frontmatter: null,
    frontmatterTags: [],
    frontmatterError: false,
  };
  const excluded: [number, number][] = [];

  const tree = parser.parse(text);
  tree.iterate({
    enter(ref) {
      const name = ref.name;
      const from = ref.from;
      const to = ref.to;
      if (name === "Frontmatter") {
        excluded.push([from, to]);
        out.frontmatterPosition = pos(from, to);
        const content = ref.node.getChild("FrontmatterContent");
        const doc = parseDocument(content ? text.slice(content.from, content.to) : "");
        if (doc.errors.length > 0) {
          out.frontmatterError = true;
        } else {
          const data: unknown = doc.toJS() ?? {};
          if (typeof data === "object" && !Array.isArray(data)) {
            out.frontmatter = data as Record<string, unknown>;
            out.frontmatterTags = frontmatterTagsOf(out.frontmatter);
          } else {
            out.frontmatterError = true;
          }
        }
        return false;
      }
      if (EXCLUDED.has(name)) {
        excluded.push([from, to]);
        return false;
      }
      if (name === "Wikilink" || name === "Embed") {
        const target = ref.node.getChild("WikilinkTarget");
        if (target) {
          const alias = ref.node.getChild("WikilinkAlias");
          const link = text.slice(target.from, target.to);
          const entry: LinkCache = {
            link,
            original: text.slice(from, to),
            displayText: alias ? text.slice(alias.from, alias.to) : link,
            position: pos(from, to),
          };
          (name === "Embed" ? out.embeds : out.links).push(entry);
        }
        return false;
      }
      if (name === "Link" || name === "Image") {
        const entry = markdownLink(ref.node, text, pos);
        if (entry) (name === "Image" ? out.embeds : out.links).push(entry);
        return;
      }
      if (name === "Tag") {
        out.tags.push({ tag: text.slice(from, to), position: pos(from, to) });
        return false;
      }
      const hm = /^(?:ATX|Setext)Heading([1-6])$/.exec(name);
      if (hm) {
        let end = to;
        while (end > from && text.charCodeAt(end - 1) === 13) end--; // \r belongs to the line terminator
        out.headings.push({ heading: headingText(ref.node, text), level: Number(hm[1]), position: pos(from, end) });
        // keep descending: tags inside headings are real tags
      }
      return;
    },
  });

  // Blocks: `^id` at end of line outside excluded ranges (SPEC f).
  excluded.sort((a, b) => a[0] - b[0]);
  const isExcluded = (p: number) => {
    let lo = 0;
    let hi = excluded.length - 1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      const [f, t] = excluded[mid]!;
      if (p < f) hi = mid - 1;
      else if (p >= t) lo = mid + 1;
      else return true;
    }
    return false;
  };
  let lineStart = 0;
  while (lineStart <= text.length) {
    let lineEnd = text.indexOf("\n", lineStart);
    if (lineEnd < 0) lineEnd = text.length;
    const line = text.slice(lineStart, lineEnd).trimEnd();
    const caret = line.lastIndexOf("^");
    if (caret >= 0) {
      const m = BLOCK_ID.exec(line.slice(Math.max(0, caret - 1)));
      if (m) {
        const from = lineStart + caret;
        if (!isExcluded(from)) out.blocks.push({ id: m[1]!, position: pos(from, from + 1 + m[1]!.length) });
      }
    }
    lineStart = lineEnd + 1;
  }
  return out;
}

function markdownLink(node: SyntaxNode, text: string, pos: (a: number, b: number) => Pos): LinkCache | null {
  const url = node.getChild("URL");
  if (!url) return null;
  let raw = text.slice(url.from, url.to);
  if (raw.startsWith("<") && raw.endsWith(">")) raw = raw.slice(1, -1);
  if (raw === "" || SCHEME.test(raw) || raw.startsWith("//")) return null;
  const marks = node.getChildren("LinkMark");
  const label = marks.length >= 2 ? text.slice(marks[0]!.to, marks[1]!.from) : "";
  return { link: decode(raw), original: text.slice(node.from, node.to), displayText: label, position: pos(node.from, node.to) };
}

function headingText(node: SyntaxNode, text: string): string {
  const drops: [number, number][] = [];
  const cur = node.cursor();
  while (cur.next() && cur.from < node.to) {
    if (HEADING_DROP.has(cur.name)) drops.push([cur.from, cur.to]);
  }
  let s = "";
  let at = node.from;
  for (const [f, t] of drops) {
    if (f > at) s += text.slice(at, f);
    at = Math.max(at, t);
  }
  if (at < node.to) s += text.slice(at, node.to);
  return s.replace(/\s*\r?\n\s*/g, " ").trim();
}
