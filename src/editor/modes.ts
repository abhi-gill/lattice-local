// Editor modes. One Compartment holds everything mode-specific so switching is a pure reconfigure
// that never touches the document (EDIT-05, L-04/A1): reading view is the SAME EditorView with markers
// always hidden and the document locked, not a second renderer.
import { Compartment, EditorState, type Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { livePreview, markersAlwaysHidden } from "./live-preview";
import { readingFacet } from "./live-preview/reveal";
import { linkDisplay } from "./links/wikilink-display";
import { syncAnnotation } from "./peer-sync";

export type EditorMode = "live" | "source" | "reading";

export { readingFacet };

/** Holds the Live Preview / reading parts so mode switches never rebuild the state. */
export const modeCompartment = new Compartment();

/** Wider margins, no caret: a clean reading surface. */
export const readingTheme = EditorView.theme({
  ".cm-content": { maxWidth: "46rem", margin: "0 auto", padding: "32px 40px", caretColor: "transparent" },
  ".cm-cursor, .cm-dropCursor": { display: "none !important" },
  ".cm-scroller": { fontFamily: "var(--font-text, system-ui, sans-serif)" },
});

/**
 * Reading view is locked at the transaction level too: readOnly/editable only gate user input, so a
 * widget calling view.dispatch() would still edit. Peer deliveries and external reloads pass; they keep
 * the shown text equal to the file.
 */
const readingLock = EditorState.changeFilter.of((tr) => {
  if (tr.annotation(syncAnnotation)) return true;
  return tr.isUserEvent("external");
});

/** Extensions for one editor mode: "source" has none of the Live Preview decorations. */
export function modeExtensions(mode: EditorMode): Extension {
  if (mode === "source") return [];
  if (mode === "reading") {
    return [
      livePreview(),
      linkDisplay,
      markersAlwaysHidden.of(true),
      readingFacet.of(true),
      EditorState.readOnly.of(true),
      EditorView.editable.of(false),
      readingLock,
      readingTheme,
    ];
  }
  return [livePreview(), linkDisplay];
}

/** Switch a mounted view between modes (a pure reconfigure: the document is never touched). */
export function setMode(view: EditorView, mode: EditorMode): void {
  view.dispatch({ effects: modeCompartment.reconfigure(modeExtensions(mode)) });
}
