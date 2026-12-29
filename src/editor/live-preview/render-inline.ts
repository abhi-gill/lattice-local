// Renders a snippet of inline markdown (a table cell) as DOM nodes built from a Lezer parse.
// Note text is untrusted (T-01-56): every node is made with createElement / createTextNode, links
// carry only data-href / data-link attributes (never href or src), and no HTML sink is used.
import { markdownLanguage } from "@codemirror/lang-markdown";
import type { SyntaxNode } from "@lezer/common";
import type { MarkdownParser } from "@lezer/markdown";
import { Highlight, Tag, Wikilink } from "../grammar";

// Inline-only grammar: Frontmatter is a document-level construct and must not fire in a cell.
const parser = (markdownLanguage.parser as MarkdownParser).configure([Wikilink, Tag, Highlight]);

/** Marker nodes whose text is syntax, not content. */
const MARKERS = new Set([
  "EmphasisMark",
  "StrikethroughMark",
  "HighlightMark",
  "CodeMark",
  "LinkMark",
  "WikilinkMark",
  "WikilinkSeparator",
  "URL",
  "LinkTitle",
  "LinkLabel",
]);

function el(tag: string, cls: string | null, parent: Node): HTMLElement {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  parent.appendChild(e);
  return e;
}

function text(parent: Node, s: string): void {
  if (s) parent.appendChild(document.createTextNode(s));
}

/** Children of `node` rendered into `parent`, text between children copied verbatim. */
function renderChildren(src: string, node: SyntaxNode, parent: Node, from = node.from, to = node.to): void {
  let pos = from;
  for (let c = node.firstChild; c; c = c.nextSibling) {
    if (c.from < pos || c.to > to) continue;
    text(parent, src.slice(pos, c.from));
    renderNode(src, c, parent);
    pos = c.to;
  }
  text(parent, src.slice(pos, to));
}

function contentBetweenMarks(src: string, node: SyntaxNode, parent: Node): void {
  const marks = node.getChildren(node.name === "Link" ? "LinkMark" : "CodeMark");
  const first = marks[0];
  const last = marks[marks.length - 1];
  if (node.name === "Link") {
    // [text](url): content sits between the first two LinkMarks.
    if (marks.length >= 2) renderChildren(src, node, parent, marks[0].to, marks[1].from);
    return;
  }
  if (first && last && first !== last) text(parent, src.slice(first.to, last.from));
  else text(parent, src.slice(node.from, node.to));
}

function renderNode(src: string, node: SyntaxNode, parent: Node): void {
  if (MARKERS.has(node.name)) return;
  switch (node.name) {
    case "StrongEmphasis":
      return renderChildren(src, node, el("strong", null, parent));
    case "Emphasis":
      return renderChildren(src, node, el("em", null, parent));
    case "Strikethrough":
      return renderChildren(src, node, el("del", null, parent));
    case "Highlight":
      return renderChildren(src, node, el("mark", "cm-highlight", parent));
    case "InlineCode":
      return contentBetweenMarks(src, node, el("code", "cm-code", parent));
    case "Escape":
      return text(parent, src.slice(node.from + 1, node.to));
    case "Tag":
      return text(el("span", "cm-tag", parent), src.slice(node.from, node.to));
    case "Wikilink": {
      const target = node.getChild("WikilinkTarget");
      const alias = node.getChild("WikilinkAlias");
      const span = el("span", "cm-wikilink", parent);
      const t = target ? src.slice(target.from, target.to) : "";
      span.setAttribute("data-link", t);
      text(span, alias ? src.slice(alias.from, alias.to) : t);
      return;
    }
    case "Embed":
      return text(el("span", "cm-embed", parent), src.slice(node.from, node.to));
    case "Link": {
      const url = node.getChild("URL");
      const span = el("span", "cm-link", parent);
      if (url) span.setAttribute("data-href", src.slice(url.from, url.to));
      contentBetweenMarks(src, node, span);
      return;
    }
    case "Image":
      return text(el("span", "cm-image-chip", parent), src.slice(node.from, node.to));
    default:
      if (node.firstChild) return renderChildren(src, node, parent);
      return text(parent, src.slice(node.from, node.to));
  }
}

/** Inline markdown -> DocumentFragment of safe DOM nodes. */
export function renderInline(source: string): DocumentFragment {
  const frag = document.createDocumentFragment();
  const tree = parser.parse(source);
  const top = tree.topNode;
  const para = top.firstChild;
  if (!para || para.name !== "Paragraph" || para.from !== 0 || para.to !== source.length) {
    // Not a single inline paragraph (e.g. a cell that reads as a list marker): show as plain text.
    text(frag, source);
    return frag;
  }
  renderChildren(source, para, frag);
  return frag;
}
