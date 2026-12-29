// Block Live Preview: tables, callouts, nested lists and fenced code, computed in a StateField and
// provided DIRECTLY via EditorView.decorations.from(field). CodeMirror forbids block widgets and
// line-break-covering replaces from function (ViewPlugin) sources, so none of these may live in
// the inline plugin (L-03). The field rebuilds on doc change, selection change or a new syntax
// tree, and never touches the document (lossless invariant, L-02).
import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import { EditorSelection, type EditorState, Prec, type Range, StateField } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, keymap } from "@codemirror/view";
import type { Tree } from "@lezer/common";
import { buildCallouts } from "./callouts";
import { buildCode } from "./code-blocks";
import { buildLists } from "./lists";
import { isRevealed } from "./reveal";
import { mermaidBlock } from "./mermaid";
import { MermaidWidget } from "./mermaid-widget";
import { TableWidget } from "./table-widget";

export type Out = Range<Decoration>[];
export type Builder = (state: EditorState, tree: Tree, out: Out, atomic: Out) => void;

const tableSourceLine = Decoration.line({ class: "cm-table-source" });

/** Tables: replaced by a block widget while untouched; raw lines styled as source when touched. */
export const buildTables: Builder = (state, tree, out, atomic) => {
  const doc = state.doc;
  tree.iterate({
    enter: (ref) => {
      if (ref.name !== "Table") return;
      const first = doc.lineAt(ref.from);
      const last = doc.lineAt(ref.to);
      // Inside a quote or list item the node does not span whole lines; leave those as source.
      if (first.from !== ref.from || last.to !== ref.to) return false;
      if (isRevealed(state, ref.from, ref.to)) {
        for (let n = first.number; n <= last.number; n++) out.push(tableSourceLine.range(doc.line(n).from));
      } else {
        const deco = Decoration.replace({
          widget: new TableWidget(doc.sliceString(ref.from, ref.to)),
          block: true,
        }).range(ref.from, ref.to);
        out.push(deco);
        atomic.push(deco);
      }
      return false;
    },
  });
};

/** ```mermaid fences: rendered as a diagram widget until touched; then ordinary code lines. */
export const buildMermaid: Builder = (state, tree, out, atomic) => {
  tree.iterate({
    enter: (ref) => {
      if (ref.name !== "FencedCode") return;
      const block = mermaidBlock(state, ref.node);
      if (block && !isRevealed(state, block.from, block.to)) {
        const deco = Decoration.replace({ widget: new MermaidWidget(block.code), block: true }).range(block.from, block.to);
        out.push(deco);
        atomic.push(deco);
      }
      return false;
    },
  });
};

interface Built {
  decorations: DecorationSet;
  atomic: DecorationSet;
  tree: Tree;
  /** Block widget ranges (tables, diagrams) currently rendered (used to enter them from the keyboard). */
  tables: { from: number; to: number }[];
}

function build(state: EditorState): Built {
  // Complete the tree (bounded) so a table below the viewport is not seen half-parsed.
  const tree = ensureSyntaxTree(state, state.doc.length, 50) ?? syntaxTree(state);
  const out: Out = [];
  const atomic: Out = [];
  buildTables(state, tree, out, atomic);
  buildCallouts(state, tree, out, atomic);
  buildLists(state, tree, out, atomic);
  buildMermaid(state, tree, out, atomic);
  buildCode(state, tree, out, atomic);
  const tables: { from: number; to: number }[] = [];
  const set = Decoration.set(atomic, true);
  set.between(0, state.doc.length, (from, to, d) => {
    if ((d.spec as { block?: boolean }).block) tables.push({ from, to });
  });
  return { decorations: Decoration.set(out, true), atomic: set, tree, tables };
}

export const blockDecorations = StateField.define<Built>({
  create: build,
  update(value, tr) {
    if (!tr.docChanged && !tr.selection && syntaxTree(tr.state) === value.tree && !tr.reconfigured) return value;
    return build(tr.state);
  },
  provide: (f) => [
    EditorView.decorations.from(f, (v) => v.decorations),
    EditorView.atomicRanges.of((view) => view.state.field(f).atomic),
    // Vertical motion treats a rendered table as one block and would hop over it, so the cursor
    // could never enter (and reveal) it by keyboard. Enter it explicitly from the adjacent line.
    Prec.high(
      keymap.of([
        { key: "ArrowDown", run: (view) => enterTable(view, f, 1) },
        { key: "ArrowUp", run: (view) => enterTable(view, f, -1) },
      ]),
    ),
  ],
});

function enterTable(view: EditorView, field: StateField<Built>, dir: 1 | -1): boolean {
  const sel = view.state.selection;
  if (sel.ranges.length !== 1 || !sel.main.empty) return false;
  const doc = view.state.doc;
  const line = doc.lineAt(sel.main.head);
  const next = line.number + dir;
  if (next < 1 || next > doc.lines) return false;
  const target = doc.line(next);
  const hit = view.state.field(field).tables.find((t) => (dir === 1 ? t.from === target.from : t.to === target.to));
  if (!hit) return false;
  view.dispatch({ selection: EditorSelection.cursor(dir === 1 ? hit.from : hit.to), scrollIntoView: true, userEvent: "select" });
  return true;
}
