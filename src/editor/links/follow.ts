// Click-to-follow for [[wikilinks]], ![[embeds]] and markdown links. The editor only decides WHAT was
// clicked; navigation, creation and external launch are injected through `linkActionsFacet` so this module
// has no workspace/ipc dependency. A plain click follows only links that are rendered (inactive) at
// mousedown: the mousedown itself moves the cursor and would otherwise reveal the source first.
import { syntaxTree } from "@codemirror/language";
import { Facet, type EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";
import { isRevealed, readingFacet } from "../live-preview/reveal";
import { renderedLinks, sourcePathFacet } from "./wikilink-display";

export interface LinkActions {
  /** Open `linktext` (may carry #Heading / #^block) relative to `sourcePath`; creates unresolved targets. */
  openLink(linktext: string, sourcePath: string, newLeaf: boolean): Promise<void> | void;
  /** Hand an absolute url to the Rust `open_external` command (which enforces the scheme allowlist). */
  openExternal(url: string): Promise<void> | void;
}

export const linkActionsFacet = Facet.define<LinkActions, LinkActions | null>({
  combine: (v) => (v.length ? (v[v.length - 1] as LinkActions) : null),
});

export type LinkHit =
  | { kind: "wikilink"; linktext: string; from: number; to: number }
  | { kind: "external"; url: string; from: number; to: number }
  | { kind: "relative"; linktext: string; from: number; to: number };

const EXTERNAL = /^(https?:\/\/|mailto:)/i;
const ANY_SCHEME = /^[A-Za-z][A-Za-z0-9+.-]*:/;

function decode(s: string): string {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
}

function hitOf(node: SyntaxNode, state: EditorState): LinkHit | null {
  const doc = state.doc;
  if (node.name === "Wikilink" || node.name === "Embed") {
    const t = node.getChild("WikilinkTarget");
    if (!t) return null;
    const linktext = doc.sliceString(t.from, t.to).trim();
    return linktext === "" ? null : { kind: "wikilink", linktext, from: node.from, to: node.to };
  }
  if (node.name === "Link") {
    const u = node.getChild("URL");
    if (!u) return null;
    let url = doc.sliceString(u.from, u.to).trim();
    if (url.startsWith("<") && url.endsWith(">")) url = url.slice(1, -1);
    if (url === "") return null;
    if (EXTERNAL.test(url)) return { kind: "external", url, from: node.from, to: node.to };
    if (ANY_SCHEME.test(url) || url.startsWith("//") || url.startsWith("#")) return null; // never launched
    return { kind: "relative", linktext: decode(url), from: node.from, to: node.to };
  }
  return null;
}

/** The link construct containing `pos`, if any. */
export function linkAt(state: EditorState, pos: number): LinkHit | null {
  const tree = syntaxTree(state);
  for (const side of [1, -1] as const) {
    for (let n: SyntaxNode | null = tree.resolveInner(pos, side); n; n = n.parent) {
      const h = hitOf(n, state);
      if (h && pos >= h.from && pos <= h.to) return h;
    }
  }
  return null;
}

export interface Mods {
  button: number;
  metaKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
}

export function wantsNewLeaf(m: Mods): boolean {
  return m.button === 1 || (m.altKey && (m.metaKey || m.ctrlKey));
}

/** Follow a hit through the injected actions. */
export function followHit(view: EditorView, hit: LinkHit, newLeaf: boolean): void {
  const actions = view.state.facet(linkActionsFacet);
  if (!actions) return;
  const source = view.state.facet(sourcePathFacet);
  const run = hit.kind === "external" ? actions.openExternal(hit.url) : actions.openLink(hit.linktext, source, newLeaf);
  void Promise.resolve(run).catch(() => undefined);
}

/** Pure decision used by the DOM handlers and the tests. */
export function decideFollow(
  state: EditorState,
  hit: LinkHit,
  mods: Mods,
  renderedAtMouseDown: boolean,
): { follow: boolean; newLeaf: boolean } {
  const mod = mods.metaKey || mods.ctrlKey;
  const newLeaf = wantsNewLeaf(mods);
  if (mods.button === 1) return { follow: true, newLeaf };
  if (mod) return { follow: true, newLeaf };
  if (mods.button !== 0 || mods.altKey) return { follow: false, newLeaf: false };
  // Reading view: every link is rendered, so a plain click always follows (a drag selection is filtered by the caller).
  if (state.facet(readingFacet)) return { follow: true, newLeaf: false };
  return { follow: renderedAtMouseDown && state.facet(renderedLinks), newLeaf: false };
}

interface Pending {
  hit: LinkHit;
  rendered: boolean;
}
const pending = new WeakMap<EditorView, Pending>();

function chipHit(e: Event): LinkHit | null {
  const el = (e.target as Element | null)?.closest?.(".cm-embed-chip") as HTMLElement | null;
  const lt = el?.dataset.linktext;
  return lt ? { kind: "wikilink", linktext: lt.trim(), from: -1, to: -1 } : null;
}

function hitFromEvent(view: EditorView, e: MouseEvent): { hit: LinkHit; rendered: boolean } | null {
  const chip = chipHit(e);
  if (chip) return { hit: chip, rendered: true };
  const pos = view.posAtCoords({ x: e.clientX, y: e.clientY }, false);
  if (pos === null) return null;
  const hit = linkAt(view.state, pos);
  if (!hit) return null;
  return { hit, rendered: !isRevealed(view.state, hit.from, hit.to) };
}

export function onMouseDown(e: MouseEvent, view: EditorView): boolean {
  pending.delete(view);
  const found = hitFromEvent(view, e);
  if (found) pending.set(view, found);
  return false;
}

export function onClick(e: MouseEvent, view: EditorView): boolean {
  const p = pending.get(view);
  pending.delete(view);
  const now = hitFromEvent(view, e);
  const found = now ?? p;
  if (!found) return false;
  // A drag that selected text is not a click on the link.
  if (!view.state.selection.main.empty && !(e.metaKey || e.ctrlKey)) return false;
  const prior = p?.rendered ?? found.rendered;
  const d = decideFollow(view.state, found.hit, e, prior);
  if (!d.follow) return false;
  e.preventDefault();
  followHit(view, found.hit, d.newLeaf);
  return true;
}

export function onAuxClick(e: MouseEvent, view: EditorView): boolean {
  if (e.button !== 1) return false;
  const found = hitFromEvent(view, e);
  if (!found) return false;
  e.preventDefault();
  followHit(view, found.hit, true);
  return true;
}

/** Follow handlers. Source mode: only Mod+click (or middle click) follows, because `renderedLinks` is off. */
export const linkFollow = EditorView.domEventHandlers({
  mousedown: onMouseDown,
  click: onClick,
  auxclick: onAuxClick,
});

/**
 * Select `[col, col + len)` on zero-based `line` and scroll it into view (search results). Out-of-range
 * input is clamped to the document; the editor text is never changed.
 */
export function revealRange(view: EditorView, line: number, col: number, len: number): void {
  const doc = view.state.doc;
  const l = doc.line(Math.min(Math.max(line, 0), doc.lines - 1) + 1);
  const from = l.from + Math.min(Math.max(col, 0), l.length);
  const to = Math.min(from + Math.max(len, 0), l.to);
  view.dispatch({ selection: { anchor: from, head: to }, effects: EditorView.scrollIntoView(from, { y: "center" }) });
}
