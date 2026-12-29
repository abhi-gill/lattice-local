// Inline Live Preview: a ViewPlugin that styles inline constructs and hides their markers unless
// the selection touches the owning construct. Decisions come from the @lezer/markdown syntaxTree
// (plan 01-10 grammar). Built over view.visibleRanges only (T-01-47).
//
// Constraints from CodeMirror: decorations supplied through a plugin (a function source) must not
// be block widgets and must not replace line breaks. Every replace below is single-line (checked)
// and nothing here sets `block: true`. Block constructs are plan 01-16.
//
// Marker hiding uses EMPTY replace decorations. Every non-empty replaced range (markers and
// widgets) is also registered with atomicRanges so keyboard/vertical motion and deletion treat a
// hidden marker as one unit. atomicRanges does NOT protect selection or copy: a non-empty
// selection may start/end inside a hidden range, and copy reads the document, so it always yields
// source markup. Empty cursors inside shown widgets are handled by selection-guard.ts.
import { syntaxTree } from "@codemirror/language";
import { type EditorState, type Range } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate } from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";
import { isCalloutToken } from "./callouts";
import { isRevealed, markersAlwaysHidden, revealEnabled } from "./reveal";
import { widgetShown, widgetSpec } from "./widget-spec";

const HIDE = Decoration.replace({});
const mark = (cls: string) => Decoration.mark({ class: cls });
const line = (cls: string) => Decoration.line({ class: cls });

const MARKS = {
  em: mark("cm-em"),
  strong: mark("cm-strong"),
  strike: mark("cm-strike"),
  highlight: mark("cm-highlight"),
  code: mark("cm-code"),
  link: mark("cm-link"),
  tag: mark("cm-tag"),
  wikilink: mark("cm-wikilink"),
  embed: mark("cm-embed"),
  taskDone: mark("cm-task-done"),
};

const EMPHASIS_LIKE: Record<string, { deco: Decoration; marks: string }> = {
  Emphasis: { deco: MARKS.em, marks: "EmphasisMark" },
  StrongEmphasis: { deco: MARKS.strong, marks: "EmphasisMark" },
  Strikethrough: { deco: MARKS.strike, marks: "StrikethroughMark" },
  Highlight: { deco: MARKS.highlight, marks: "HighlightMark" },
  InlineCode: { deco: MARKS.code, marks: "CodeMark" },
};

interface Built {
  decorations: DecorationSet;
  atomic: DecorationSet;
}

function build(view: EditorView): Built {
  const state = view.state;
  const doc = state.doc;
  const out: Range<Decoration>[] = [];
  const hidden: Range<Decoration>[] = [];
  const lineDecos = new Set<string>();

  const sameLine = (a: number, b: number) => doc.lineAt(a).number === doc.lineAt(b).number;
  const hide = (from: number, to: number) => {
    if (to > from && sameLine(from, to)) hidden.push(HIDE.range(from, to));
  };
  const addLine = (at: number, cls: string) => {
    const key = at + ":" + cls;
    if (lineDecos.has(key)) return;
    lineDecos.add(key);
    out.push(line(cls).range(at));
  };
  /** Marker range extended over one following space so `# ` and `> ` vanish together. */
  const withSpace = (to: number) => (doc.sliceString(to, to + 1) === " " ? to + 1 : to);
  const lineRevealed = (pos: number) => {
    const l = doc.lineAt(pos);
    return isRevealed(state, l.from, l.to);
  };

  const visit = (node: SyntaxNode) => {
    const name = node.name;
    const atx = /^ATXHeading([1-6])$/.exec(name);
    if (atx) {
      addLine(doc.lineAt(node.from).from, "cm-h" + atx[1]);
      if (!lineRevealed(node.from)) {
        for (const m of node.getChildren("HeaderMark")) {
          // The closing `#`s of `# Title #` hide together with the space before them.
          const closing = m.from > node.from + 1;
          if (closing) hide(doc.sliceString(m.from - 1, m.from) === " " ? m.from - 1 : m.from, m.to);
          else hide(m.from, withSpace(m.to));
        }
      }
      return;
    }
    if (name === "SetextHeading1" || name === "SetextHeading2") {
      addLine(doc.lineAt(node.from).from, name === "SetextHeading1" ? "cm-h1" : "cm-h2");
      return;
    }
    const em = EMPHASIS_LIKE[name];
    if (em) {
      out.push(em.deco.range(node.from, node.to));
      if (!isRevealed(state, node.from, node.to)) for (const m of node.getChildren(em.marks)) hide(m.from, m.to);
      return;
    }
    switch (name) {
      case "QuoteMark":
        // Lazy-continuation lines belong to the quote but carry no mark, so style by mark.
        addLine(doc.lineAt(node.from).from, "cm-quote");
        if (!lineRevealed(node.from)) hide(node.from, withSpace(node.to));
        return;
      case "Link": {
        const marks = node.getChildren("LinkMark");
        if (marks.length < 2) return;
        out.push(MARKS.link.range(marks[0].to, marks[1].from));
        // The callout title token `[!type]` is owned by the callout builder (blocks.ts): its icon widget
        // replaces the whole token while the line is not touched, and the raw token must show while it is.
        // Hiding the brackets here as well would overlap that replace (render order undefined: the icon
        // could vanish) and would hide the brackets on a touched line.
        const calloutOwned = isCalloutToken(state, node.from);
        if (!calloutOwned && !isRevealed(state, node.from, node.to)) {
          hide(marks[0].from, marks[0].to);
          hide(marks[1].from, node.to);
        }
        return;
      }
      case "Image": {
        const spec = widgetSpec(node, state);
        if (spec) addWidget(spec);
        return;
      }
      case "Tag":
        out.push(MARKS.tag.range(node.from, node.to));
        return;
      case "Wikilink": {
        const target = node.getChild("WikilinkTarget");
        const alias = node.getChild("WikilinkAlias");
        const sep = node.getChild("WikilinkSeparator");
        const shown = alias ?? target;
        if (shown) out.push(MARKS.wikilink.range(shown.from, shown.to));
        if (!isRevealed(state, node.from, node.to)) {
          const open = node.firstChild;
          const close = node.lastChild;
          if (open?.name === "WikilinkMark") hide(open.from, open.to);
          if (close && close !== open && close.name === "WikilinkMark") hide(close.from, close.to);
          if (alias && sep && target) hide(target.from, sep.to);
        }
        return;
      }
      case "Embed":
        out.push(MARKS.embed.range(node.from, node.to));
        return;
      case "ListMark": {
        const item = node.parent;
        if (item?.name !== "ListItem") return;
        if (item.parent?.name === "BulletList" && item.getChild("Task")) {
          if (!lineRevealed(node.from)) hide(node.from, withSpace(node.to));
          return;
        }
        const spec = widgetSpec(node, state);
        if (spec) addWidget(spec);
        return;
      }
      case "TaskMarker":
      case "HorizontalRule": {
        const spec = widgetSpec(node, state);
        if (spec) addWidget(spec);
        if (name === "TaskMarker" && /[xX]/.test(doc.sliceString(node.from + 1, node.from + 2))) {
          const end = doc.lineAt(node.from).to;
          if (end > node.to) out.push(MARKS.taskDone.range(node.to, end));
        }
        return;
      }
    }
  };

  const addWidget = (spec: NonNullable<ReturnType<typeof widgetSpec>>) => {
    if (!widgetShown(spec, state)) return;
    hidden.push(Decoration.replace({ widget: spec.widget }).range(spec.from, spec.to));
  };

  const tree = syntaxTree(state);
  const seen = new Set<string>();
  for (const vr of view.visibleRanges) {
    tree.iterate({
      from: vr.from,
      to: vr.to,
      enter: (ref) => {
        // Nodes that straddle two visible ranges are entered twice; handle each node once.
        const key = `${ref.from}:${ref.to}:${ref.type.id}`;
        if (seen.has(key)) return;
        seen.add(key);
        visit(ref.node);
      },
    });
  }

  // Drop any replace that overlaps an earlier one (nested constructs share boundaries).
  hidden.sort((a, b) => a.from - b.from || a.to - b.to);
  const kept: Range<Decoration>[] = [];
  let end = -1;
  for (const r of hidden) {
    if (r.from < end) continue;
    kept.push(r);
    end = r.to;
  }
  const all = out.concat(kept);
  return { decorations: Decoration.set(all, true), atomic: Decoration.set(kept, true) };
}

export const livePreviewInline = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    atomic: DecorationSet;
    constructor(view: EditorView) {
      ({ decorations: this.decorations, atomic: this.atomic } = build(view));
    }
    update(u: ViewUpdate) {
      if (u.docChanged || u.selectionSet || u.viewportChanged || treeChanged(u.startState, u.state) || facetsChanged(u)) {
        ({ decorations: this.decorations, atomic: this.atomic } = build(u.view));
      }
    }
  },
  {
    decorations: (v) => v.decorations,
    provide: (p) => EditorView.atomicRanges.of((view) => view.plugin(p)?.atomic ?? Decoration.none),
  },
);

function treeChanged(a: EditorState, b: EditorState): boolean {
  return syntaxTree(a) !== syntaxTree(b);
}

function facetsChanged(u: ViewUpdate): boolean {
  return u.startState.facet(revealEnabled) !== u.state.facet(revealEnabled) ||
    u.startState.facet(markersAlwaysHidden) !== u.state.facet(markersAlwaysHidden);
}
