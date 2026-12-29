// Restore a historical version into a live buffer (NAV-12).
//
// Restore is an ordinary, undoable CM6 transaction: the normal autosave then writes it through the
// lossless path. There is deliberately no special write path here.
//  - The stored snapshot carries the file's BOM verbatim; docTextFromDisk strips it (the BOM lives in meta).
//  - Line breaks are normalized to the buffer's own convention (state.lineBreak), never doc.toString().
import type { EditorView } from "@codemirror/view";
import { docTextFromDisk, type BufferMeta } from "./buffer";

export interface RestoreDeps {
  view: EditorView;
  meta: BufferMeta;
  save: { flush(): Promise<void> };
  path: string;
  versionText: string;
  snapshotNow(path: string): Promise<boolean>;
}

export async function restoreVersion(deps: RestoreDeps): Promise<{ changed: boolean }> {
  const { view, meta, save, path, versionText } = deps;
  if (meta.readOnly) throw new Error("read-only");
  // 1. disk == buffer, 2. keep the current content as a version (best effort: history may be disabled).
  await save.flush();
  try {
    await deps.snapshotNow(path);
  } catch {
    // History is a side store; a failure must not block the restore.
  }
  // 3. BOM stripped, EOL normalized to the buffer's convention.
  const insert = docTextFromDisk(versionText, meta).split(/\r\n|\r|\n/).join(view.state.lineBreak);
  if (insert === view.state.sliceDoc()) return { changed: false };
  // 4. One undoable transaction.
  view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert }, userEvent: "restore" });
  return { changed: true };
}
