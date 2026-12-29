// One shared editor buffer per open path, so tab switches keep undo history and unsaved edits.
import { EditorState, Prec, type ChangeSet, type Extension, type TransactionSpec } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { docTextFromDisk, openBuffer, type BufferMeta } from "../editor/buffer";
import { deliver, peerSyncExtension, type PeerStore } from "../editor/peer-sync";
import { SaveController } from "../editor/save";
import type { TFile } from "../model/TFile";
import type { Vault } from "../model/Vault";

export interface BufferEntry {
  /** Last known state; when a view is attached the view's state is authoritative. */
  state: EditorState;
  meta: BufferMeta;
  save: SaveController;
  /**
   * The most recently edited mounted view. The SaveController reads text from it; every view of the
   * path holds identical text (peer-sync), so which one it is does not matter for what gets written.
   */
  view: EditorView | null;
  /** Every mounted view of this buffer by view id (one per leaf showing the note). */
  peers: Map<string, EditorView>;
}

/** Notes above this many characters open read-only (Pitfall 10). */
export const LARGE_FILE_CHARS = 2_000_000;

/**
 * Autosave hook: notifies the path's SaveController only when the document actually changed.
 * The controller is looked up lazily because the extension set is built before the entry exists.
 */
export function saveNotifier(path: string, peek: (path: string) => BufferEntry | undefined): Extension {
  return EditorView.updateListener.of((update) => {
    if (update.docChanged) peek(path)?.save.notifyDocChanged();
  });
}

export type ExtensionsFactory = (note: { path: string; text: string }) => Extension[];

export class BufferStore implements PeerStore {
  private entries = new Map<string, BufferEntry>();
  private loading = new Map<string, Promise<BufferEntry>>();
  private isReferenced: ((path: string) => boolean) | null = null;
  private viewIndex = new WeakMap<EditorView, { entry: BufferEntry; viewId: string }>();
  private readonly vault: Vault;
  private readonly extensionsFactory: ExtensionsFactory;

  constructor(vault: Vault, extensionsFactory: ExtensionsFactory) {
    this.vault = vault;
    this.extensionsFactory = extensionsFactory;
  }

  has(path: string): boolean {
    return this.entries.has(path);
  }

  peek(path: string): BufferEntry | undefined {
    return this.entries.get(path);
  }

  paths(): string[] {
    return [...this.entries.keys()];
  }

  get(file: TFile): Promise<BufferEntry> {
    const existing = this.entries.get(file.path);
    if (existing) return Promise.resolve(existing);
    const pending = this.loading.get(file.path);
    if (pending) return pending;
    const p = this.load(file).finally(() => this.loading.delete(file.path));
    this.loading.set(file.path, p);
    return p;
  }

  private async load(file: TFile): Promise<BufferEntry> {
    const path = file.path;
    const note = await this.vault.rawRead(path);
    const text = docTextFromDisk(note.text, { bom: note.bom });
    const large = text.length > LARGE_FILE_CHARS;
    // Highest precedence: peers and the "active view" pointer update before any other listener reads state.
    const extensions = [...this.extensionsFactory({ path, text }), Prec.highest(peerSyncExtension(this))];
    if (large) extensions.push(EditorState.readOnly.of(true), EditorView.editable.of(false));
    const { state, meta } = openBuffer(path, note, extensions);
    if (large && !meta.readOnly) {
      meta.readOnly = true;
      meta.readOnlyReason = "large file";
    }
    const entry: BufferEntry = { state, meta, view: null, peers: new Map(), save: undefined as unknown as SaveController };
    entry.save = new SaveController({
      getState: () => entry.view?.state ?? entry.state,
      dispatch: (spec: TransactionSpec) => {
        if (entry.view) entry.view.dispatch(spec);
        else entry.state = entry.state.update(spec).state;
      },
      meta,
      deps: {
        write: (p, t, sha) => this.vault.rawWrite(p, t, sha),
        read: (p) => this.vault.rawRead(p),
        create: async (p, t) => {
          await this.vault.create(p, t);
          return { sha256: this.vault.shaOf(p) ?? "" };
        },
        setTimer: (fn, ms) => setTimeout(fn, ms),
        clearTimer: (h) => clearTimeout(h as ReturnType<typeof setTimeout>),
      },
    });
    this.entries.set(path, entry);
    return entry;
  }

  // ---- peer views (same note in several panes) --------------------------

  /** The state a newly mounted view should start from: the live text, not the stale detached state. */
  currentState(path: string): EditorState | undefined {
    const e = this.entries.get(path);
    return e ? (e.view?.state ?? e.state) : undefined;
  }

  registerView(path: string, viewId: string, view: EditorView): void {
    const entry = this.entries.get(path);
    if (!entry) return;
    entry.peers.set(viewId, view);
    this.viewIndex.set(view, { entry, viewId });
    entry.view ??= view;
  }

  unregisterView(path: string, viewId: string): void {
    const entry = this.entries.get(path);
    if (!entry) return;
    const view = entry.peers.get(viewId);
    if (!view) return;
    // Keep the latest text so a later mount (or release flush) sees it.
    if (entry.view === view) entry.state = view.state;
    entry.peers.delete(viewId);
    this.viewIndex.delete(view);
    if (entry.view === view) entry.view = entry.peers.values().next().value ?? null;
  }

  viewInfo(view: EditorView): { path: string; viewId: string } | undefined {
    const info = this.viewIndex.get(view);
    return info ? { path: info.entry.meta.path, viewId: info.viewId } : undefined;
  }

  /** Replay `changes` (made in `fromViewId`) into every other view of `path`; the sender becomes the active view. */
  broadcast(path: string, changes: ChangeSet, fromViewId: string): void {
    const entry = this.entries.get(path);
    const from = entry?.peers.get(fromViewId);
    if (!entry || !from) return;
    entry.view = from;
    for (const [id, peer] of entry.peers) if (id !== fromViewId) deliver(peer, changes, from);
  }

  /** Vault rename: the buffer follows the file. */
  rekey(oldPath: string, newPath: string): void {
    const entry = this.entries.get(oldPath);
    if (!entry) return;
    this.entries.delete(oldPath);
    entry.meta.path = newPath;
    this.entries.set(newPath, entry);
  }

  /** Workspace installs this so release() never drops a buffer a leaf still shows. */
  setReferenceCheck(fn: (path: string) => boolean): void {
    this.isReferenced = fn;
  }

  /** Drop the buffer unless a leaf references it. Callers flush first. Returns whether it was dropped. */
  release(path: string): boolean {
    const entry = this.entries.get(path);
    if (!entry) return false;
    if (this.isReferenced?.(path)) return false;
    entry.save.dispose();
    this.entries.delete(path);
    return true;
  }
}
