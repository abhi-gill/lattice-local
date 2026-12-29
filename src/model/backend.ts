// The injected I/O boundary for the model layer. The only implementation that touches
// src/ipc is ipc-backend.ts; tests inject an in-memory fake.

export interface BackendTreeEntry {
  path: string;
  isDir: boolean;
  kind: string;
  mtimeMs: number;
  size: number;
}

export interface BackendNoteRead {
  text: string;
  sha256: string;
  eol: "lf" | "crlf" | "cr" | "mixed";
  bom: boolean;
  finalNewline: boolean;
}

export interface BackendChange {
  path: string;
  kind: string;
  from?: string;
}

export interface BackendChangeBatch {
  changes: BackendChange[];
  overflow: boolean;
}

export interface VaultBackend {
  tree(): Promise<BackendTreeEntry[]>;
  read(path: string): Promise<BackendNoteRead>;
  write(path: string, text: string, baseSha: string): Promise<{ sha256: string; wrote: boolean }>;
  create(path: string, text: string): Promise<{ sha256: string }>;
  mkdir(path: string): Promise<void>;
  rename(from: string, to: string): Promise<void>;
  trash(path: string): Promise<void>;
  onChanges(handler: (batch: BackendChangeBatch) => void): Promise<() => void>;
}
