// The ONLY file in src/model that imports src/ipc.
import { createFolder, createNote, indexSnapshot, onFileChanged, onIndexChanged, onIndexReady, readNote, renameEntry, trashEntry, vaultTree, writeNote } from "../ipc";
import type { VaultBackend } from "./backend";
import type { IndexBackend } from "./MetadataCache";

export function createIpcBackend(): VaultBackend {
  return {
    tree: () => vaultTree(),
    read: (path) => readNote(path),
    write: (path, text, baseSha) => writeNote(path, text, baseSha),
    create: (path, text) => createNote(path, text),
    mkdir: (path) => createFolder(path),
    rename: (from, to) => renameEntry(from, to),
    trash: (path) => trashEntry(path),
    onChanges: (handler) => onFileChanged(handler),
  };
}

export function createIpcIndexBackend(): IndexBackend {
  return {
    snapshot: (onChunk) => indexSnapshot(onChunk),
    onChanged: (handler) => onIndexChanged(handler),
    onReady: (handler) => onIndexReady(handler),
  };
}
