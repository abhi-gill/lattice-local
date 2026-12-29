// Wikilink / embed display: unresolved styling for [[links]] and chips for ![[embeds]] (L-08: embeds never
// load content). Bracket hiding for [[links]] itself lives in live-preview/inline.ts; this plugin adds what
// needs the link resolver. Note text is untrusted: DOM is createElement + textContent only, no href (T-01-50).
import { syntaxTree } from "@codemirror/language";
import { Facet, StateEffect, type Range } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, ViewPlugin, WidgetType, type ViewUpdate } from "@codemirror/view";
import { isRevealed, markersAlwaysHidden, revealEnabled } from "../live-preview/reveal";

export type LinkResolverFn = (linktext: string, sourcePath: string) => { path: string | null };

/** Resolves a link target; absent resolver means "assume resolved" (no unresolved styling). */
export const linkResolverFacet = Facet.define<LinkResolverFn, LinkResolverFn | null>({
  combine: (v) => (v.length ? (v[v.length - 1] as LinkResolverFn) : null),
});

/** Path of the note this buffer belongs to (relative links and resolution context). */
export const sourcePathFacet = Facet.define<string, string>({
  combine: (v) => (v.length ? (v[v.length - 1] as string) : ""),
});

/** True while links are rendered (Live Preview / reading): a plain click then follows an inactive link. */
export const renderedLinks = Facet.define<boolean, boolean>({
  combine: (v) => v.some(Boolean),
});

/** Dispatched when the MetadataCache resolves anew so unresolved styling refreshes. */
export const refreshLinks = StateEffect.define<null>();

/** Text before `|` and the part after `#` of a wikilink body. */
export function linkpathOfText(linktext: string): string {
  const i = linktext.indexOf("#");
  return (i < 0 ? linktext : linktext.slice(0, i)).trim();
}

export class EmbedChipWidget extends WidgetType {
  readonly label: string;
  /** Raw target (with any #subpath) used by the click handler. */
  readonly linktext: string;
  constructor(label: string, linktext: string) {
    super();
    this.label = label;
    this.linktext = linktext;
  }
  eq(other: WidgetType): boolean {
    return other instanceof EmbedChipWidget && other.label === this.label && other.linktext === this.linktext;
  }
  toDOM(): HTMLElement {
    const chip = document.createElement("span");
    chip.className = "cm-embed-chip";
    chip.dataset.linktext = this.linktext;
    const icon = document.createElement("span");
    icon.className = "cm-embed-chip-icon";
    icon.textContent = "⧉";
    const text = document.createElement("span");
    text.className = "cm-embed-chip-label";
    text.textContent = this.label;
    chip.append(icon, text);
    return chip;
  }
  ignoreEvent(): boolean {
    return false;
  }
}

const UNRESOLVED = Decoration.mark({ class: "cm-wikilink-unresolved" });

interface Built {
  decorations: DecorationSet;
  atomic: DecorationSet;
}

function build(view: EditorView): Built {
  const state = view.state;
  const doc = state.doc;
  const resolve = state.facet(linkResolverFacet);
  const source = state.facet(sourcePathFacet);
  const marks: Range<Decoration>[] = [];
  const chips: Range<Decoration>[] = [];
  const seen = new Set<string>();
  const tree = syntaxTree(state);
  for (const vr of view.visibleRanges) {
    tree.iterate({
      from: vr.from,
      to: vr.to,
      enter: (ref) => {
        if (ref.name !== "Wikilink" && ref.name !== "Embed") return;
        const key = `${ref.from}:${ref.to}`;
        if (seen.has(key)) return false;
        seen.add(key);
        const target = ref.node.getChild("WikilinkTarget");
        if (!target) return false;
        const alias = ref.node.getChild("WikilinkAlias");
        const raw = doc.sliceString(target.from, target.to);
        const lp = linkpathOfText(raw);
        if (ref.name === "Wikilink") {
          if (resolve && lp !== "" && resolve(lp, source).path === null) {
            const shown = alias ?? target;
            marks.push(UNRESOLVED.range(shown.from, shown.to));
          }
          return false;
        }
        // Embed chip (single line only; replace decorations from plugins must not span line breaks).
        if (isRevealed(state, ref.from, ref.to)) return false;
        if (doc.lineAt(ref.from).number !== doc.lineAt(ref.to).number) return false;
        const label = alias ? doc.sliceString(alias.from, alias.to) : raw;
        chips.push(Decoration.replace({ widget: new EmbedChipWidget(label, raw) }).range(ref.from, ref.to));
        return false;
      },
    });
  }
  return { decorations: Decoration.set(marks.concat(chips), true), atomic: Decoration.set(chips, true) };
}

export const wikilinkDisplay = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    atomic: DecorationSet;
    constructor(view: EditorView) {
      ({ decorations: this.decorations, atomic: this.atomic } = build(view));
    }
    update(u: ViewUpdate) {
      const refreshed = u.transactions.some((t) => t.effects.some((e) => e.is(refreshLinks)));
      const facets =
        u.startState.facet(revealEnabled) !== u.state.facet(revealEnabled) ||
        u.startState.facet(markersAlwaysHidden) !== u.state.facet(markersAlwaysHidden) ||
        u.startState.facet(linkResolverFacet) !== u.state.facet(linkResolverFacet) ||
        u.startState.facet(sourcePathFacet) !== u.state.facet(sourcePathFacet);
      if (u.docChanged || u.selectionSet || u.viewportChanged || refreshed || facets || syntaxTree(u.startState) !== syntaxTree(u.state)) {
        ({ decorations: this.decorations, atomic: this.atomic } = build(u.view));
      }
    }
  },
  {
    decorations: (v) => v.decorations,
    provide: (p) => EditorView.atomicRanges.of((view) => view.plugin(p)?.atomic ?? Decoration.none),
  },
);

export const wikilinkTheme = EditorView.baseTheme({
  ".cm-wikilink-unresolved": { opacity: "0.65", textDecorationStyle: "dashed" },
  ".cm-embed-chip": {
    cursor: "pointer",
    padding: "0 6px",
    borderRadius: "8px",
    backgroundColor: "var(--lp-code-bg, rgba(128, 128, 128, 0.18))",
    color: "var(--lp-link, #4a8cff)",
    fontSize: "0.9em",
  },
  ".cm-embed-chip-icon": { marginRight: "4px", opacity: "0.7" },
});

/** Live Preview / reading link parts: resolver-aware display plus "rendered links follow on plain click". */
export const linkDisplay = [wikilinkDisplay, wikilinkTheme, renderedLinks.of(true)];
