// Mermaid diagrams for ```mermaid fences. Owner-approved package (mermaid 12.x), lazy-loaded so the
// editor bundle does not pay for it until a diagram is actually shown.
//
// Safety model (T-01-59):
//  - securityLevel "strict" (labels are sanitized by mermaid's DOMPurify, click handlers are off),
//    startOnLoad false, htmlLabels off so labels are plain SVG text, and an explicit size cap.
//  - Mermaid returns an SVG *string*. It is never assigned to an HTML sink: it is parsed with
//    DOMParser as image/svg+xml and the nodes are imported, after an allow-list pass that removes
//    scripts, foreignObject, event-handler attributes and any non-fragment href.
//  - No network: mermaid fetches nothing for these diagram types and the CSP (script-src 'self',
//    connect-src ipc only) stays unchanged; chunks load from the app's own origin.
//  - Any failure (parse, render, sanitize) rejects; callers fall back to the raw code block.
import type { SyntaxNode } from "@lezer/common";
import type { EditorState } from "@codemirror/state";

type MermaidApi = (typeof import("mermaid"))["default"];

let loader: Promise<MermaidApi> | null = null;
let counter = 0;
const cache = new Map<string, string>();
const CACHE_MAX = 32;

async function mermaidApi(): Promise<MermaidApi> {
  loader ??= import("mermaid").then((m) => {
    const api = m.default;
    api.initialize({
      startOnLoad: false,
      securityLevel: "strict",
      theme: "neutral",
      htmlLabels: false,
      flowchart: { htmlLabels: false },
      suppressErrorRendering: true,
      maxTextSize: 20000,
      maxEdges: 300,
      logLevel: "fatal",
    });
    return api;
  });
  return loader;
}

const ALLOWED_HREF = /^#/;
const DROP = new Set(["script", "foreignobject", "iframe", "object", "embed", "image", "a", "animate", "set", "audio", "video"]);

/** Allow-list pass over parsed SVG: defense in depth on top of mermaid's own sanitizer. */
export function sanitizeSvg(root: Element): void {
  const walk = (el: Element) => {
    for (const child of Array.from(el.children)) {
      if (DROP.has(child.localName.toLowerCase())) {
        child.remove();
        continue;
      }
      walk(child);
    }
    for (const attr of Array.from(el.attributes)) {
      const name = attr.name.toLowerCase();
      if (name.startsWith("on")) el.removeAttribute(attr.name);
      else if ((name === "href" || name === "xlink:href") && !ALLOWED_HREF.test(attr.value.trim())) el.removeAttribute(attr.name);
      else if (/url\s*\(\s*['"]?\s*(?!#)/i.test(attr.value)) el.removeAttribute(attr.name);
    }
  };
  walk(root);
  // Embedded stylesheets may not pull anything in from outside the document.
  for (const style of Array.from(root.getElementsByTagName("style"))) {
    style.textContent = (style.textContent ?? "")
      .replace(/@import[^;]*;?/gi, "")
      .replace(/url\s*\((?!\s*['"]?#)[^)]*\)/gi, "none");
  }
  if (root.localName.toLowerCase() === "svg") {
    for (const attr of Array.from(root.attributes)) if (attr.name.toLowerCase().startsWith("on")) root.removeAttribute(attr.name);
  }
}

/** Parse a mermaid-produced SVG string into a sanitized element (no HTML sinks). */
export function svgFromString(svg: string): SVGElement {
  const doc = new DOMParser().parseFromString(svg, "image/svg+xml");
  const root = doc.documentElement;
  if (!root || root.localName !== "svg" || doc.getElementsByTagName("parsererror").length) {
    throw new Error("mermaid produced unparsable SVG");
  }
  sanitizeSvg(root);
  return document.importNode(root, true) as unknown as SVGElement;
}

/** Renders diagram source to a sanitized SVG element. Rejects on any error. Never throws sync. */
export async function renderMermaid(source: string): Promise<SVGElement> {
  const hit = cache.get(source);
  if (hit !== undefined) return svgFromString(hit);
  const api = await mermaidApi();
  const id = `lattice-mermaid-${++counter}`;
  try {
    await api.parse(source); // validates without touching the DOM
    const { svg } = await api.render(id, source);
    const el = svgFromString(svg);
    if (cache.size >= CACHE_MAX) cache.delete(cache.keys().next().value as string);
    cache.set(source, svg);
    return el;
  } finally {
    // render() parks a temp node in <body>; make sure no failure leaves one behind.
    document.getElementById(id)?.remove();
    document.getElementById("d" + id)?.remove();
  }
}

export interface MermaidBlock {
  from: number;
  to: number;
  code: string;
}

/**
 * A `FencedCode` node that is a closed, whole-line fence whose info string is exactly `mermaid`
 * (case-sensitive, no extra attributes). Anything else stays an ordinary code block.
 */
export function mermaidBlock(state: EditorState, node: SyntaxNode): MermaidBlock | null {
  if (node.name !== "FencedCode") return null;
  const doc = state.doc;
  const info = node.getChild("CodeInfo");
  if (!info || doc.sliceString(info.from, info.to).trim() !== "mermaid") return null;
  const marks = node.getChildren("CodeMark");
  if (marks.length < 2) return null; // unclosed fence: still being typed
  const first = doc.lineAt(node.from);
  const last = doc.lineAt(node.to);
  if (first.from !== node.from || last.to !== node.to || last.number === first.number) return null;
  const code = last.number - first.number > 1 ? doc.sliceString(doc.line(first.number + 1).from, doc.line(last.number - 1).to) : "";
  return { from: node.from, to: node.to, code };
}
