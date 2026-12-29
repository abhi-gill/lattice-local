// Same-file change broadcasting between editor views. Two panes showing one note each own an
// EditorView (own selection, own undo history) but must hold identical text. A local doc change in
// one view is replayed into every other view of the path as an annotated transaction that is not
// added to history and not re-broadcast. The SaveController reads text from the most recently
// edited view (see BufferStore), so a note is saved once, not once per view.
import { Annotation, Transaction, type ChangeSet } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

/** Marks a transaction that was delivered by a peer (or is otherwise not a local user edit). */
export const syncAnnotation = Annotation.define<boolean>();

export interface PeerStore {
  /** Which buffer path / view id a view was registered under (undefined for unregistered views). */
  viewInfo(view: EditorView): { path: string; viewId: string } | undefined;
  broadcast(path: string, changes: ChangeSet, fromViewId: string): void;
}

/** Update listener: forwards local doc changes to the other views of the same path. */
export function peerSyncExtension(store: PeerStore) {
  return EditorView.updateListener.of((update) => {
    if (!update.docChanged) return;
    if (update.transactions.every((t) => t.annotation(syncAnnotation))) return;
    const info = store.viewInfo(update.view);
    if (info) store.broadcast(info.path, update.changes, info.viewId);
  });
}

/** Deliver `changes` (made in `from`) into `target`, falling back to a full replace if docs diverged. */
export function deliver(target: EditorView, changes: ChangeSet, from: EditorView): void {
  const annotations = [syncAnnotation.of(true), Transaction.addToHistory.of(false)];
  if (changes.length === target.state.doc.length) {
    target.dispatch({ changes, annotations });
    return;
  }
  const text = from.state.doc;
  target.dispatch({ changes: { from: 0, to: target.state.doc.length, insert: text }, annotations });
}
