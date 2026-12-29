// Tiny observable bridge to the active markdown EditorView. MarkdownView publishes; panels (outline,
// status bar) subscribe. The view is never wrapped in reactive state (Pitfall 6).
import type { EditorView } from "@codemirror/view";

type Listener = (view: EditorView | null) => void;

let current: EditorView | null = null;
const changeListeners = new Set<Listener>();
const updateListeners = new Set<Listener>();

export function getActiveEditor(): EditorView | null {
  return current;
}

/** Publish the active editor (or `null`). No-op if unchanged. */
export function setActiveEditor(view: EditorView | null): void {
  if (current === view) return;
  current = view;
  for (const cb of [...changeListeners]) cb(view);
}

/** Clear only if `view` is still the active one (a destroyed leaf must not clear a newer editor). */
export function clearActiveEditor(view: EditorView): void {
  if (current === view) setActiveEditor(null);
}

export function onActiveEditorChange(cb: Listener): () => void {
  changeListeners.add(cb);
  return () => changeListeners.delete(cb);
}

/** Fired when the ACTIVE editor's document or selection changed. */
export function onActiveEditorUpdate(cb: Listener): () => void {
  updateListeners.add(cb);
  return () => updateListeners.delete(cb);
}

export function notifyEditorUpdate(view: EditorView): void {
  if (view !== current) return;
  for (const cb of [...updateListeners]) cb(view);
}
