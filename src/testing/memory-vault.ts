// Test-only in-memory vault mirroring the Rust vault_read / vault_write contract.
import type { CreateResult, Eol, NoteRead, TreeEntry, VaultEntryKind, WriteResult } from "../ipc/types";

export const STALE_MESSAGE = "file changed on disk since it was read";

const enc = new TextEncoder();
const dec = new TextDecoder("utf-8", { ignoreBOM: true }); // keep U+FEFF inside text

export async function sha256(bytes: Uint8Array): Promise<string> {
  const buf = await crypto.subtle.digest("SHA-256", bytes as BufferSource);
  return Array.from(new Uint8Array(buf), (b) => b.toString(16).padStart(2, "0")).join("");
}

/** Mirrors vault-fs detect_eol. */
export function detectEol(bytes: Uint8Array): Eol {
  let crlf = 0;
  let cr = 0;
  let lf = 0;
  for (let i = 0; i < bytes.length; i++) {
    const b = bytes[i];
    if (b === 0x0d && bytes[i + 1] === 0x0a) {
      crlf++;
      i++;
    } else if (b === 0x0d) cr++;
    else if (b === 0x0a) lf++;
  }
  if (!crlf && !cr) return "lf";
  if (crlf && !cr && !lf) return "crlf";
  if (!crlf && cr && !lf) return "cr";
  return "mixed";
}

interface Entry {
  bytes: Uint8Array;
  mtimeMs: number;
}

export const DENIED_MESSAGE = "path is not accessible";
export const EXISTS_MESSAGE = "target already exists";
export const ESCAPE_MESSAGE = "path escapes vault";

function checkPath(path: string): void {
  const parts = path.split("/");
  if (path.startsWith("/") || parts.some((c) => c === ".." || c === "")) throw ESCAPE_MESSAGE;
  if (parts.some((c) => c.toLowerCase() === ".git" || c.toLowerCase().startsWith(".env"))) throw DENIED_MESSAGE;
}

function kindOf(path: string): VaultEntryKind {
  if (path.endsWith(".md")) return "md";
  if (path.endsWith(".canvas")) return "canvas";
  if (path.endsWith(".base")) return "base";
  return "other";
}

export type VaultMutation =
  | { kind: "write" | "create" | "trash" | "mkdir"; path: string }
  | { kind: "rename"; path: string; from: string };

export class MemoryVault {
  private mutationListeners: ((m: VaultMutation) => void)[] = [];

  /** Test hook: called after each successful content/structure change (the mock index follows it). */
  onMutation(cb: (m: VaultMutation) => void): () => void {
    this.mutationListeners.push(cb);
    return () => {
      this.mutationListeners = this.mutationListeners.filter((l) => l !== cb);
    };
  }

  private mutated(m: VaultMutation): void {
    for (const l of [...this.mutationListeners]) l(m);
  }

  private files = new Map<string, Entry>();
  /** Explicit (possibly empty) directories; others are inferred from file path prefixes. */
  readonly dirs = new Set<string>();
  readonly trashed = new Map<string, Entry>();
  writeCount = 0;

  seed(path: string, textOrBytes: string | Uint8Array): void {
    const bytes = typeof textOrBytes === "string" ? enc.encode(textOrBytes) : textOrBytes;
    this.files.set(path, { bytes, mtimeMs: Date.now() });
  }

  paths(): string[] {
    return [...this.files.keys()].sort();
  }

  has(path: string): boolean {
    return this.files.has(path);
  }

  bytes(path: string): Uint8Array {
    const e = this.files.get(path);
    if (!e) throw new Error(`mock: no such file ${path}`);
    return e.bytes;
  }

  text(path: string): string {
    return dec.decode(this.bytes(path));
  }

  private dirExists(path: string): boolean {
    if (this.dirs.has(path)) return true;
    return [...this.files.keys(), ...this.dirs].some((p) => p.startsWith(path + "/"));
  }

  tree(): TreeEntry[] {
    const dirs = new Set<string>(this.dirs);
    for (const f of this.files.keys()) {
      const parts = f.split("/");
      for (let i = 1; i < parts.length; i++) dirs.add(parts.slice(0, i).join("/"));
    }
    const out: TreeEntry[] = [...dirs].map((path) => ({ path, isDir: true, kind: "other", mtimeMs: 0, size: 0 }));
    for (const [path, e] of this.files) {
      out.push({ path, isDir: false, kind: kindOf(path), mtimeMs: e.mtimeMs, size: e.bytes.length });
    }
    return out.sort((a, b) => a.path.localeCompare(b.path));
  }

  async create(path: string, text: string): Promise<CreateResult> {
    checkPath(path);
    if (this.files.has(path) || this.dirExists(path)) throw EXISTS_MESSAGE;
    const bytes = enc.encode(text);
    this.files.set(path, { bytes, mtimeMs: Date.now() });
    const result = { sha256: await sha256(bytes) };
    this.mutated({ kind: "create", path });
    return result;
  }

  mkdir(path: string): void {
    checkPath(path);
    if (this.files.has(path) || this.dirExists(path)) throw EXISTS_MESSAGE;
    this.dirs.add(path);
    this.mutated({ kind: "mkdir", path });
  }

  rename(from: string, to: string): void {
    checkPath(from);
    checkPath(to);
    if (this.files.has(to) || this.dirExists(to)) throw EXISTS_MESSAGE;
    const e = this.files.get(from);
    if (e) {
      this.files.delete(from);
      this.files.set(to, e);
    } else if (this.dirExists(from)) {
      for (const [p, v] of [...this.files]) {
        if (p.startsWith(from + "/")) {
          this.files.delete(p);
          this.files.set(to + p.slice(from.length), v);
        }
      }
      for (const d of [...this.dirs]) {
        if (d === from || d.startsWith(from + "/")) {
          this.dirs.delete(d);
          this.dirs.add(to + d.slice(from.length));
        }
      }
    } else throw "no such entry";
    this.mutated({ kind: "rename", path: to, from });
  }

  trash(path: string): void {
    checkPath(path);
    const e = this.files.get(path);
    if (e) {
      this.files.delete(path);
      this.trashed.set(path, e);
      this.mutated({ kind: "trash", path });
      return;
    }
    if (!this.dirExists(path)) throw "no such entry";
    for (const [p, v] of [...this.files]) {
      if (p.startsWith(path + "/")) {
        this.files.delete(p);
        this.trashed.set(p, v);
      }
    }
    for (const d of [...this.dirs]) if (d === path || d.startsWith(path + "/")) this.dirs.delete(d);
    this.mutated({ kind: "trash", path });
  }

  async readNote(path: string): Promise<NoteRead> {
    checkPath(path);
    const bytes = this.bytes(path);
    const last = bytes[bytes.length - 1];
    return {
      text: dec.decode(bytes),
      sha256: await sha256(bytes),
      eol: detectEol(bytes),
      bom: bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf,
      finalNewline: last === 0x0a || last === 0x0d,
    };
  }

  async write(path: string, text: string, baseSha: string): Promise<WriteResult> {
    const current = this.bytes(path);
    const cur = await sha256(current);
    if (cur !== baseSha) throw STALE_MESSAGE;
    const next = enc.encode(text);
    if (next.length === current.length && next.every((b, i) => b === current[i])) {
      return { sha256: cur, wrote: false };
    }
    this.files.set(path, { bytes: next, mtimeMs: Date.now() });
    this.writeCount++;
    const result = { sha256: await sha256(next), wrote: true };
    this.mutated({ kind: "write", path });
    return result;
  }
}
