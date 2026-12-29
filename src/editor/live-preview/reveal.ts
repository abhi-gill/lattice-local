// Reveal logic: markers are hidden unless the selection touches the construct that owns them.
import { Facet, type EditorSelection, type EditorState } from "@codemirror/state";

/** True (default) in live mode: markers show while touched. False: markers are never hidden. */
export const revealEnabled = Facet.define<boolean, boolean>({
  combine: (v) => (v.length ? v[v.length - 1] : true),
});

/** True in reading mode: markers are hidden even when the selection touches them. */
export const markersAlwaysHidden = Facet.define<boolean, boolean>({
  combine: (v) => (v.length ? v[v.length - 1] : false),
});

/** True in reading view: links follow on a single plain click and text is locked. */
export const readingFacet = Facet.define<boolean, boolean>({
  combine: (v) => (v.length ? v[v.length - 1] : false),
});

/** Inclusive on both ends: a cursor directly before or after a construct touches it. */
export function touches(selection: EditorSelection, from: number, to: number): boolean {
  for (const r of selection.ranges) if (r.from <= to && r.to >= from) return true;
  return false;
}

/** Whether the raw source of [from, to] must be shown under the current selection and facets. */
export function isRevealed(state: EditorState, from: number, to: number): boolean {
  if (!state.facet(revealEnabled)) return true;
  if (state.facet(markersAlwaysHidden)) return false;
  return touches(state.selection, from, to);
}
