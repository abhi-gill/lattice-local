// Test-only mock of the Rust vault index: `index_snapshot` streams the in-memory vault's metadata over the
// mocked Channel, and every memoryVault mutation produces a seq-numbered `index:changed` delta shaped like
// Rust's. Mirrors the Rust contract: no delta before the first snapshot (no index yet), no empty deltas.
import { extractMetadata, type CachedMetadata } from "../../editor/grammar/extract";
import { resolveLinkpath, linkpathOf } from "../../model/MetadataCache";
import type { CountMap, IndexChanged, IndexChunk, IndexFileEntry } from "../../ipc/types";
import { emitEvent, endChannel, registerMockCommand, sendChannelMessage } from "../mock-ipc";
import { memoryVault } from "./vault-basic";

const CHUNK = 300;

interface Graph {
  resolved: Record<string, CountMap>;
  unresolved: Record<string, CountMap>;
}

interface Known {
  notes: Map<string, { text: string; cache: CachedMetadata }>;
  graph: Graph;
}

let known: Known | null = null;
let seq = 0;
let chain: Promise<unknown> = Promise.resolve();

const isMd = (p: string): boolean => p.length > 3 && p.toLowerCase().endsWith(".md");

function scan(): Known {
  const notes = new Map<string, { text: string; cache: CachedMetadata }>();
  const all = memoryVault.paths();
  for (const p of all) {
    if (!isMd(p) || p.split("/").some((c) => c.startsWith("."))) continue;
    const text = memoryVault.text(p);
    notes.set(p, { text, cache: extractMetadata(text) });
  }
  const paths = all.filter((p) => !p.split("/").some((c) => c.startsWith(".")));
  const graph: Graph = { resolved: {}, unresolved: {} };
  for (const [src, n] of notes) {
    for (const l of [...n.cache.links, ...n.cache.embeds]) {
      const dest = resolveLinkpath(paths, l.link, src);
      const bucket = dest ? (graph.resolved[src] ??= {}) : (graph.unresolved[src] ??= {});
      const key = dest ?? linkpathOf(l.link);
      bucket[key] = (bucket[key] ?? 0) + 1;
    }
  }
  return { notes, graph };
}

const same = (a: CountMap | undefined, b: CountMap | undefined): boolean => JSON.stringify(a ?? {}) === JSON.stringify(b ?? {});

function diff(before: Known, after: Known): Omit<IndexChanged, "seq"> | null {
  const upserts: IndexFileEntry[] = [];
  const removes: string[] = [];
  for (const [p, n] of after.notes) {
    if (before.notes.get(p)?.text !== n.text) upserts.push({ path: p, mtime: Date.now(), size: n.text.length, cache: n.cache });
  }
  for (const p of before.notes.keys()) if (!after.notes.has(p)) removes.push(p);
  const resolved: Record<string, CountMap | null> = {};
  const unresolved: Record<string, CountMap | null> = {};
  const sources = new Set([...before.notes.keys(), ...after.notes.keys()]);
  for (const s of sources) {
    const gone = !after.notes.has(s);
    if (gone) {
      if (before.notes.has(s)) {
        resolved[s] = null;
        unresolved[s] = null;
      }
      continue;
    }
    if (!same(before.graph.resolved[s], after.graph.resolved[s])) resolved[s] = after.graph.resolved[s] ?? {};
    if (!same(before.graph.unresolved[s], after.graph.unresolved[s])) unresolved[s] = after.graph.unresolved[s] ?? {};
  }
  if (!upserts.length && !removes.length && !Object.keys(resolved).length && !Object.keys(unresolved).length) return null;
  return { upserts, removes, resolved, unresolved };
}

registerMockCommand("index_snapshot", (a) => {
  known = scan();
  const files: IndexFileEntry[] = memoryVault.paths().map((path) => {
    const n = known!.notes.get(path);
    return { path, mtime: 1, size: n ? n.text.length : 0, ...(n ? { cache: n.cache } : {}) };
  });
  const send = (c: IndexChunk): void => sendChannelMessage(a.onEvent, c);
  for (let i = 0; i < files.length; i += CHUNK) send({ kind: "files", files: files.slice(i, i + CHUNK) });
  send({ kind: "graph", resolved: known.graph.resolved, unresolved: known.graph.unresolved });
  send({ kind: "done", seq });
  endChannel(a.onEvent);
});

memoryVault.onMutation(() => {
  if (!known) return;
  const after = scan();
  const d = diff(known, after);
  known = after;
  if (!d) return;
  const payload: IndexChanged = { seq: ++seq, ...d };
  chain = chain.then(() => emitEvent("index:changed", payload));
});

/** Test hook: announce a finished scan (what Rust does after opening a vault). */
export function emitMockIndexReady(): Promise<void> {
  return emitEvent("index:ready", { seq });
}

/** Test hook: forget the mock index (as if no vault were open). */
export function resetMockIndex(): void {
  known = null;
  seq = 0;
}

/** Resolves once every queued `index:changed` has been delivered. */
export function mockIndexIdle(): Promise<unknown> {
  return chain;
}
