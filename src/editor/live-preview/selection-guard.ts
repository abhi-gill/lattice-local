// Keeps an EMPTY cursor out of the interior of a shown widget range (e.g. a click on a checkbox
// glyph resolving to a position between its brackets). Non-empty ranges are left alone so that
// selecting across a widget and copying still yields the exact source text. Typing/deleting
// transactions (docChanged) are never rewritten.
import { EditorSelection, EditorState, type Transaction, type TransactionSpec } from "@codemirror/state";
import { syntaxTree } from "@codemirror/language";
import { widgetShown, widgetSpec } from "./widget-spec";

/** Shown widget range strictly containing `pos`, judged by what the user saw in `seen`. */
function widgetAround(state: EditorState, seen: EditorState, pos: number): { from: number; to: number } | null {
  const tree = syntaxTree(state);
  for (const side of [1, -1] as const) {
    for (let n: ReturnType<typeof tree.resolveInner> | null = tree.resolveInner(pos, side); n; n = n.parent) {
      const spec = widgetSpec(n, state);
      if (spec && spec.from < pos && pos < spec.to && widgetShown(spec, seen)) return spec;
    }
  }
  return null;
}

export const selectionGuard = EditorState.transactionFilter.of((tr: Transaction): TransactionSpec | readonly TransactionSpec[] => {
  if (!tr.selection || tr.docChanged) return tr;
  let changed = false;
  const ranges = tr.selection.ranges.map((r) => {
    if (!r.empty) return r;
    const w = widgetAround(tr.state, tr.startState, r.head);
    if (!w) return r;
    changed = true;
    const target = r.head - w.from < w.to - r.head ? w.from : w.to;
    return EditorSelection.cursor(target, r.assoc);
  });
  if (!changed) return tr;
  return [tr, { selection: EditorSelection.create(ranges, tr.selection.mainIndex), sequential: false }];
});
