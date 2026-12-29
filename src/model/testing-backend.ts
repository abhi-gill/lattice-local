// In-memory VaultBackend for unit tests (model, app, and the Playwright harness).
import type { BackendChangeBatch, BackendNoteRead, BackendTreeEntry, VaultBackend } from "./backend";

export class FakeBackend implements VaultBackend {
  files = new Map<string, { text: string; version: number; mtimeMs: number }>();
  dirs = new Set<string>();
  calls: string[] = [];
  handler: ((b: BackendChangeBatch) => void) | null = null;
  private clock = 1000;

  constructor(initial: Record<string, string> = {}) {
    for (const [p, t] of Object.entries(initial)) this.put(p, t);
  }

  private put(path: string, text: string): void {
    const parts = path.split("/");
    for (let i = 1; i < parts.length; i++) this.dirs.add(parts.slice(0, i).join("/"));
    const prev = this.files.get(path);
    this.files.set(path, { text, version: (prev?.version ?? 0) + 1, mtimeMs: this.clock++ });
  }

  sha(path: string): string {
    const f = this.files.get(path);
    return f ? `sha-${path}-${f.version}` : "";
  }

  /** Simulate an external edit (does not emit; call emit() separately). */
  externalWrite(path: string, text: string): void {
    this.put(path, text);
  }

  emit(batch: BackendChangeBatch): void {
    this.handler?.(batch);
  }

  count(prefix: string): number {
    return this.calls.filter((c) => c.startsWith(prefix)).length;
  }

  async tree(): Promise<BackendTreeEntry[]> {
    this.calls.push("tree");
    const out: BackendTreeEntry[] = [];
    for (const d of this.dirs) out.push({ path: d, isDir: true, kind: "other", mtimeMs: 0, size: 0 });
    for (const [p, f] of this.files) {
      const kind = p.endsWith(".md") ? "md" : p.endsWith(".canvas") ? "canvas" : "other";
      out.push({ path: p, isDir: false, kind, mtimeMs: f.mtimeMs, size: f.text.length });
    }
    return out;
  }

  async read(path: string): Promise<BackendNoteRead> {
    this.calls.push(`read:${path}`);
    const f = this.files.get(path);
    if (!f) throw new Error(`not found: ${path}`);
    return { text: f.text, sha256: this.sha(path), eol: "lf", bom: false, finalNewline: f.text.endsWith("\n") };
  }

  async write(path: string, text: string, baseSha: string): Promise<{ sha256: string; wrote: boolean }> {
    this.calls.push(`write:${path}`);
    if (baseSha !== this.sha(path)) throw new Error("file changed on disk");
    this.put(path, text);
    return { sha256: this.sha(path), wrote: true };
  }

  async create(path: string, text: string): Promise<{ sha256: string }> {
    this.calls.push(`create:${path}`);
    if (this.files.has(path)) throw new Error("exists");
    this.put(path, text);
    return { sha256: this.sha(path) };
  }

  async mkdir(path: string): Promise<void> {
    this.calls.push(`mkdir:${path}`);
    this.dirs.add(path);
  }

  async rename(from: string, to: string): Promise<void> {
    this.calls.push(`rename:${from}:${to}`);
    const f = this.files.get(from);
    if (!f) throw new Error("not found");
    this.files.delete(from);
    this.put(to, f.text);
  }

  async trash(path: string): Promise<void> {
    this.calls.push(`trash:${path}`);
    this.files.delete(path);
  }

  async onChanges(handler: (b: BackendChangeBatch) => void): Promise<() => void> {
    this.handler = handler;
    return () => {
      this.handler = null;
    };
  }
}
