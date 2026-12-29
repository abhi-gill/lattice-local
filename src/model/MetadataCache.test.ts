import { beforeAll, describe, expect, it, vi } from "vitest";
import resolutionJson from "../../fixtures/grammar-golden/resolution.json";
import { extractMetadata } from "../editor/grammar/extract";
import type { IndexChanged, IndexChunk } from "../ipc/types";
import { MetadataCache, resolveLinkpath, type IndexBackend } from "./MetadataCache";
import { FakeBackend } from "./testing-backend";
import { createIpcBackend, createIpcIndexBackend } from "./ipc-backend";
import { installMockIpc } from "../testing/mock-ipc";
import { memoryVault } from "../testing/mocks/vault-basic";
import "../testing/mocks/vault-ops";
import { mockIndexIdle } from "../testing/mocks/index-mock";
import { Vault } from "./Vault";

interface ResolutionCase {
  id: string;
  source: string;
  linktext: string;
  expect: string | null;
}
const corpus = resolutionJson as unknown as { files: string[]; cases: ResolutionCase[] };

describe("resolveLinkpath (golden resolution corpus)", () => {
  it(`covers all ${corpus.cases.length} cases`, () => {
    expect(corpus.cases.length).toBe(25);
  });
  for (const c of corpus.cases) {
    it(`${c.id}`, () => {
      expect(resolveLinkpath(corpus.files, c.linktext, c.source)).toBe(c.expect);
    });
  }
});

// ---- a scriptable fake index backend --------------------------------------------------------------

type NoteSpec = Record<string, string>;

class FakeIndex implements IndexBackend {
  seq = 0;
  snapshots = 0;
  /** Held open when set: lets a test interleave deltas with an in-flight hydrate. */
  gate: Promise<void> | null = null;
  changed: ((d: IndexChanged) => void) | null = null;
  ready: ((r: { seq: number }) => void) | null = null;
  notes: NoteSpec;
  constructor(notes: NoteSpec) {
    this.notes = notes;
  }

  private graph(): { resolved: Record<string, Record<string, number>>; unresolved: Record<string, Record<string, number>> } {
    const resolved: Record<string, Record<string, number>> = {};
    const unresolved: Record<string, Record<string, number>> = {};
    const paths = Object.keys(this.notes);
    for (const [p, text] of Object.entries(this.notes)) {
      for (const l of extractMetadata(text).links) {
        const dest = resolveLinkpath(paths, l.link, p);
        const bucket = dest ? (resolved[p] ??= {}) : (unresolved[p] ??= {});
        const key = dest ?? l.link.split("#")[0]!;
        bucket[key] = (bucket[key] ?? 0) + 1;
      }
    }
    return { resolved, unresolved };
  }

  async snapshot(onChunk: (c: IndexChunk) => void): Promise<void> {
    this.snapshots++;
    const seq = this.seq;
    const files = Object.entries(this.notes).map(([path, text]) => ({ path, mtime: 1, size: text.length, cache: extractMetadata(text) }));
    const g = this.graph();
    if (this.gate) await this.gate;
    onChunk({ kind: "files", files });
    onChunk({ kind: "graph", ...g });
    onChunk({ kind: "done", seq });
  }
  async onChanged(h: (d: IndexChanged) => void): Promise<() => void> {
    this.changed = h;
    return () => (this.changed = null);
  }
  async onReady(h: (r: { seq: number }) => void): Promise<() => void> {
    this.ready = h;
    return () => (this.ready = null);
  }

  /** Mutate notes and produce the delta Rust would emit. */
  write(path: string, text: string): IndexChanged {
    const before = this.graph();
    this.notes[path] = text;
    return this.deltaFrom(before, [path], []);
  }
  remove(path: string): IndexChanged {
    const before = this.graph();
    delete this.notes[path];
    return this.deltaFrom(before, [], [path]);
  }
  private deltaFrom(before: ReturnType<FakeIndex["graph"]>, ups: string[], removes: string[]): IndexChanged {
    const after = this.graph();
    const diff = (a: Record<string, Record<string, number>>, b: Record<string, Record<string, number>>) => {
      const out: Record<string, Record<string, number> | null> = {};
      for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) {
        if (JSON.stringify(a[k] ?? {}) !== JSON.stringify(b[k] ?? {})) out[k] = b[k] ?? (this.notes[k] === undefined ? null : {});
      }
      for (const r of removes) out[r] = null;
      return out;
    };
    return {
      seq: ++this.seq,
      upserts: ups.map((path) => ({ path, mtime: 2, size: this.notes[path]!.length, cache: extractMetadata(this.notes[path]!) })),
      removes,
      resolved: diff(before.resolved, after.resolved),
      unresolved: diff(before.unresolved, after.unresolved),
    };
  }
}

async function setup(notes: NoteSpec, extraFiles: Record<string, string> = {}) {
  const backend = new FakeBackend({ ...notes, ...extraFiles });
  const vault = new Vault(backend);
  await vault.load();
  const index = new FakeIndex(notes);
  const cache = new MetadataCache(vault, index);
  await cache.hydrate();
  return { vault, index, cache, backend };
}

describe("MetadataCache mirror", () => {
  const notes = {
    "A.md": "# A\nsee [[B]] and [[Missing]] #Alpha",
    "B.md": "back to [[A]] #alpha #beta",
    "dir/C.md": "---\ntags: [gamma]\n---\n[[A]]",
  };

  it("hydrates caches, resolved/unresolved links, backlinks and tags", async () => {
    const { cache, vault } = await setup(notes);
    expect(cache.isReady).toBe(true);
    expect(cache.getFileCache(vault.getFileByPath("A.md")!)?.headings[0]?.heading).toBe("A");
    expect(cache.getCache("B.md")?.links.length).toBe(1);
    expect(cache.resolvedLinks["A.md"]).toEqual({ "B.md": 1 });
    expect(cache.unresolvedLinks["A.md"]).toEqual({ Missing: 1 });
    expect(cache.getBacklinksForPath("A.md")).toEqual({ "B.md": 1, "dir/C.md": 1 });
    expect(cache.getTags()).toEqual({ "#Alpha": 2, "#beta": 1, "#gamma": 1 });
    expect(cache.getFilesWithTag("ALPHA")).toEqual(["A.md", "B.md"]);
    expect(cache.getFilesWithTag("#gamma")).toEqual(["dir/C.md"]);
  });

  it("fires resolved once on hydrate and every note has a resolvedLinks entry", async () => {
    const backend = new FakeBackend(notes);
    const vault = new Vault(backend);
    await vault.load();
    const cache = new MetadataCache(vault, new FakeIndex(notes));
    let resolved = 0;
    cache.on("resolved", () => resolved++);
    await cache.hydrate();
    expect(resolved).toBe(1);
    expect(Object.keys(cache.resolvedLinks).sort()).toEqual(["A.md", "B.md", "dir/C.md"]);
    expect(cache.resolvedLinks["dir/C.md"]).toEqual({ "A.md": 1 });
  });

  it("applies in-order deltas and fires Obsidian events", async () => {
    const { cache, index } = await setup(notes);
    const log: string[] = [];
    cache.on("changed", (f: { path: string }, data: string, c: unknown) => log.push(`changed:${f.path}:${data === ""}:${c !== null}`));
    cache.on("deleted", (f: { path: string }, prev: unknown) => log.push(`deleted:${f.path}:${prev !== null}`));
    cache.on("resolve", (f: { path: string }) => log.push(`resolve:${f.path}`));
    cache.on("resolved", () => log.push("resolved"));

    cache.applyDelta(index.write("B.md", "now [[dir/C]] #delta"));
    expect(cache.resolvedLinks["B.md"]).toEqual({ "dir/C.md": 1 });
    expect(cache.getBacklinksForPath("A.md")).toEqual({ "dir/C.md": 1 });
    expect(cache.getBacklinksForPath("dir/C.md")).toEqual({ "B.md": 1 });
    expect(cache.getTags()["#delta"]).toBe(1);
    expect(cache.getTags()["#beta"]).toBeUndefined();
    expect(log).toContain("changed:B.md:true:true");
    expect(log).toContain("resolve:B.md");
    expect(log.at(-1)).toBe("resolved");

    log.length = 0;
    cache.applyDelta(index.remove("A.md"));
    expect(log).toContain("deleted:A.md:true");
    expect(cache.getCache("A.md")).toBeNull();
    expect(cache.resolvedLinks["A.md"]).toBeUndefined();
    expect(cache.getBacklinksForPath("A.md")).toEqual({});
    expect(cache.getTags()["#Alpha"]).toBeUndefined(); // B no longer carries it
    expect(cache.getTags()["#gamma"]).toBe(1);
    expect(cache.currentSeq).toBe(2);
    expect(cache.resyncs).toBe(0);
  });

  it("a seq gap triggers exactly one resync from a fresh snapshot", async () => {
    const { cache, index } = await setup(notes);
    expect(index.snapshots).toBe(1);
    index.write("B.md", "[[dir/C]]"); // delta 1 is "lost"
    const d2 = index.write("B.md", "[[dir/C]] #later");
    index.gate = Promise.resolve();
    cache.applyDelta(d2); // seq 2 while mirror is at 0 -> gap
    cache.applyDelta(index.write("A.md", "x")); // arrives mid-resync: queued, not another resync
    await vi.waitFor(() => expect(cache.currentSeq).toBe(3));
    expect(cache.resyncs).toBe(1);
    expect(index.snapshots).toBe(2);
    expect(cache.currentSeq).toBe(index.seq);
    expect(cache.resolvedLinks["B.md"]).toEqual({ "dir/C.md": 1 });
    expect(cache.getTags()["#later"]).toBe(1);
  });

  it("queues deltas during an in-flight hydrate, drops stale ones and replays newer ones", async () => {
    const { cache, index } = await setup({ "A.md": "[[B]]", "B.md": "b" });
    let open!: () => void;
    index.gate = new Promise<void>((r) => (open = r));
    const d1 = index.write("B.md", "b [[A]]"); // seq 1, included in the snapshot below
    const pending = cache.hydrate(); // snapshot captured at seq 1
    cache.applyDelta(d1); // <= snapshot seq: dropped on replay
    const d2 = index.write("A.md", "[[B]] [[B]]"); // seq 2 arrives after the snapshot was taken
    cache.applyDelta(d2);
    open();
    await pending;
    expect(cache.currentSeq).toBe(2);
    expect(cache.resolvedLinks["A.md"]).toEqual({ "B.md": 2 });
    expect(cache.resolvedLinks["B.md"]).toEqual({ "A.md": 1 });
    expect(cache.resyncs).toBe(0);
  });

  it("a delta before the first hydrate triggers a hydrate instead of patching", async () => {
    const backend = new FakeBackend(notes);
    const vault = new Vault(backend);
    await vault.load();
    const index = new FakeIndex(notes);
    const cache = new MetadataCache(vault, index);
    cache.applyDelta(index.write("A.md", "[[B]]"));
    await cache.hydrate();
    expect(cache.isReady).toBe(true);
    expect(cache.currentSeq).toBe(1);
  });

  it("start() wires deltas and index:ready", async () => {
    const backend = new FakeBackend(notes);
    const vault = new Vault(backend);
    await vault.load();
    const index = new FakeIndex(notes);
    const cache = new MetadataCache(vault, index);
    await cache.start();
    index.changed!(index.write("B.md", "[[A]] [[A]]"));
    expect(cache.resolvedLinks["B.md"]).toEqual({ "A.md": 2 });
    index.write("B.md", "none");
    index.ready!({ seq: index.seq });
    await cache.hydrate();
    expect(cache.resolvedLinks["B.md"]).toEqual({});
    cache.dispose();
    expect(index.changed).toBeNull();
  });

  it("a failing snapshot rejects, leaves the mirror untouched and recovers on the next hydrate", async () => {
    const { cache, index } = await setup(notes);
    const real = index.snapshot.bind(index);
    index.snapshot = async () => {
      throw new Error("no vault is open");
    };
    await expect(cache.hydrate()).rejects.toThrow("no vault");
    expect(cache.getCache("A.md")).not.toBeNull();
    index.snapshot = real;
    await cache.hydrate();
    expect(cache.isReady).toBe(true);
  });
});

describe("MetadataCache link helpers", () => {
  it("getFirstLinkpathDest uses the vault file list incl. attachments and closeness", async () => {
    const { cache, vault } = await setup(
      { "A/Twin.md": "x", "B/Twin.md": "y", "B/Src.md": "z", "Home.md": "h" },
      { "Images/pic.png": "bin" },
    );
    expect(cache.getFirstLinkpathDest("Twin", "B/Src.md")?.path).toBe("B/Twin.md");
    expect(cache.getFirstLinkpathDest("Twin", "Home.md")?.path).toBe("A/Twin.md");
    expect(cache.getFirstLinkpathDest("pic.png", "Home.md")?.path).toBe("Images/pic.png");
    expect(cache.getFirstLinkpathDest("pic", "Home.md")).toBeNull();
    expect(cache.getFirstLinkpathDest("#Heading", "Home.md")?.path).toBe("Home.md");
    await vault.create("New.md", "n");
    expect(cache.getFirstLinkpathDest("New", "Home.md")?.path).toBe("New.md");
  });

  it("fileToLinktext prefers the basename and only grows the path when ambiguous", async () => {
    const { cache, vault } = await setup(
      { "A/Twin.md": "x", "B/Twin.md": "y", "Notes/Solo.md": "s", "Home.md": "h" },
      { "Images/pic.png": "bin" },
    );
    const f = (p: string) => vault.getFileByPath(p)!;
    expect(cache.fileToLinktext(f("Notes/Solo.md"), "Home.md")).toBe("Solo");
    expect(cache.fileToLinktext(f("Notes/Solo.md"), "Home.md", false)).toBe("Solo.md");
    expect(cache.fileToLinktext(f("B/Twin.md"), "Home.md")).toBe("B/Twin");
    expect(cache.fileToLinktext(f("A/Twin.md"), "Home.md")).toBe("Twin");
    expect(cache.fileToLinktext(f("Images/pic.png"), "Home.md")).toBe("pic.png");
  });

  it("tag aggregation is case-insensitive across files", async () => {
    const { cache } = await setup({ "a.md": "#Topic #topic", "b.md": "#TOPIC" });
    expect(cache.getTags()).toEqual({ "#Topic": 3 });
    expect(cache.getFilesWithTag("topic")).toEqual(["a.md", "b.md"]);
  });
});

describe("MetadataCache end to end over the mocked ipc (mock index backend)", () => {
  beforeAll(() => installMockIpc());

  async function boot() {
    const vault = new Vault(createIpcBackend());
    await vault.load();
    const cache = new MetadataCache(vault, createIpcIndexBackend());
    await cache.start();
    return { vault, cache };
  }

  it("a write adding [[Other]] updates resolvedLinks; renaming the target makes the link unresolved", async () => {
    memoryVault.seed("E2E/a.md", "plain text");
    memoryVault.seed("E2E/Other.md", "other");
    const { vault, cache } = await boot();
    expect(cache.isReady).toBe(true);
    expect(cache.resolvedLinks["E2E/a.md"]).toEqual({});

    await vault.modify(vault.getFileByPath("E2E/a.md")!, "see [[Other]]");
    await mockIndexIdle();
    await vi.waitFor(() => expect(cache.resolvedLinks["E2E/a.md"]).toEqual({ "E2E/Other.md": 1 }));
    expect(cache.getBacklinksForPath("E2E/Other.md")).toEqual({ "E2E/a.md": 1 });
    expect(cache.getCache("E2E/a.md")?.links[0]?.link).toBe("Other");

    await vault.rename(vault.getFileByPath("E2E/Other.md")!, "E2E/Renamed.md");
    await mockIndexIdle();
    await vi.waitFor(() => expect(cache.unresolvedLinks["E2E/a.md"]).toEqual({ Other: 1 }));
    expect(cache.resolvedLinks["E2E/a.md"]).toEqual({});
    expect(cache.getBacklinksForPath("E2E/Other.md")).toEqual({});
    expect(cache.resyncs).toBe(0);
    cache.dispose();
  });
});
