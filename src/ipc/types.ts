import type { CachedMetadata } from "../editor/grammar/extract";

export type Eol = "lf" | "crlf" | "cr" | "mixed";
export type VaultEntryKind = "md" | "canvas" | "base" | "other";

export interface AppInfo {
  name: string;
  version: string;
  identifier: string;
  /** True when launched with `--local-only` / `LATTICE_LOCAL_ONLY=1`. */
  localOnly?: boolean;
}

export interface VaultEntry {
  path: string;
  kind: VaultEntryKind;
}

export interface TreeEntry {
  path: string;
  isDir: boolean;
  kind: VaultEntryKind;
  mtimeMs: number;
  size: number;
}

export interface VaultInfo {
  id: string;
  name: string;
}

export type FileChangeKind = "created" | "modified" | "deleted" | "renamed";

export interface FileChange {
  path: string;
  kind: FileChangeKind;
  from?: string;
}

/** One debounced window of external changes; `overflow` means re-list the tree. */
export interface FileChangedBatch {
  changes: FileChange[];
  overflow: boolean;
}

export interface CreateResult {
  sha256: string;
}

export interface NoteRead {
  text: string;
  sha256: string;
  eol: Eol;
  bom: boolean;
  finalNewline: boolean;
}

export interface WriteResult {
  sha256: string;
  wrote: boolean;
}

export interface UpdateInfo {
  version: string;
  notes: string | null;
}

/** path -> link count, per source. */
export type CountMap = Record<string, number>;

export interface IndexFileEntry {
  path: string;
  mtime: number;
  size: number;
  /** Absent for attachments and for notes the indexer skipped (oversized or not UTF-8). */
  cache?: CachedMetadata;
}

/** `index_snapshot` stream: `files`* then one `graph`, then `done` carrying the snapshot's seq. */
export type IndexChunk =
  | { kind: "files"; files: IndexFileEntry[] }
  | { kind: "graph"; resolved: Record<string, CountMap>; unresolved: Record<string, CountMap> }
  | { kind: "done"; seq: number };

/** Seq-numbered delta; `null` in resolved/unresolved means the source was removed. */
export interface IndexChanged {
  seq: number;
  upserts: IndexFileEntry[];
  removes: string[];
  resolved: Record<string, CountMap | null>;
  unresolved: Record<string, CountMap | null>;
}

export interface IndexReady {
  seq: number;
}

/** `search_vault` options. `limitMatches` is clamped by Rust (max 5000). */
export interface SearchOptions {
  matchCase: boolean;
  regex: boolean;
  limitMatches?: number;
}

/** `line` is 1-based; `col`/`len` are UTF-16 code units relative to `preview` (highlight it directly). */
export interface SearchMatch {
  line: number;
  col: number;
  len: number;
  preview: string;
}

export interface SearchFileResult {
  path: string;
  matches: SearchMatch[];
}

/** `batch`* then exactly one `done`; every event carries the search id so stale ones can be ignored. */
export type SearchEvent =
  | { kind: "batch"; id: number; results: SearchFileResult[] }
  | { kind: "done"; id: number; truncated: boolean; cancelled: boolean; files: number; matches: number };

/** One local-history snapshot. `ts` is epoch milliseconds, `size` the UTF-8 byte length. */
export interface HistoryEntry {
  id: number;
  ts: number;
  size: number;
  sha256: string;
}
