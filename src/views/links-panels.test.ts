import { afterEach, describe, expect, it } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { extractMetadata } from "../editor/grammar/extract";
import type { IndexChanged, IndexChunk } from "../ipc/types";
import { createServices, type Services } from "../app/services";
import { resolveLinkpath, type IndexBackend } from "../model/MetadataCache";
import { FakeBackend } from "../model/testing-backend";
import BacklinksView from "./backlinks/BacklinksView.svelte";
import { backlinksFor, lineContexts } from "./backlinks/backlinks-model";
import OutgoingLinksView from "./outgoing/OutgoingLinksView.svelte";
import { outgoingFor } from "./outgoing/outgoing-model";
import UnresolvedLinksView from "./unresolved/UnresolvedLinksView.svelte";
import { unresolvedAggregate } from "./unresolved/unresolved-model";

type Counts = Record<string, Record<string, number>>;

/** Index backend deriving its graph from the FakeBackend's files; `sync()` emits the delta Rust would. */
class FakeIndex implements IndexBackend {
  seq = 0;
  private changed: ((d: IndexChanged) => void) | null = null;
  private known = new Map<string, string>();
  constructor(private readonly files: FakeBackend) {}

  private notes(): Map<string, string> {
    return new Map([...this.files.files].filter(([p]) => p.endsWith(".md")).map(([p, f]) => [p, f.text]));
  }
  private graph(notes: Map<string, string>): { resolved: Counts; unresolved: Counts } {
    const paths = [...this.files.files.keys()];
    const resolved: Counts = {};
    const unresolved: Counts = {};
    for (const [p, text] of notes) {
      resolved[p] = {};
      unresolved[p] = {};
      for (const l of [...extractMetadata(text).links, ...extractMetadata(text).embeds]) {
        const dest = resolveLinkpath(paths, l.link, p);
        const bucket = dest ? resolved[p]! : unresolved[p]!;
        const key = dest ?? l.link.split("#")[0]!;
        bucket[key] = (bucket[key] ?? 0) + 1;
      }
    }
    return { resolved, unresolved };
  }
  async snapshot(onChunk: (c: IndexChunk) => void): Promise<void> {
    const notes = this.notes();
    this.known = notes;
    onChunk({
      kind: "files",
      files: [...notes].map(([path, text]) => ({ path, mtime: 1, size: text.length, cache: extractMetadata(text) })),
    });
    onChunk({ kind: "graph", ...this.graph(notes) });
    onChunk({ kind: "done", seq: this.seq });
  }
  async onChanged(h: (d: IndexChanged) => void): Promise<() => void> {
    this.changed = h;
    return () => (this.changed = null);
  }
  async onReady(): Promise<() => void> {
    return () => undefined;
  }
  /** Re-derive from the backend and emit one delta covering everything that changed. */
  sync(): void {
    const notes = this.notes();
    const g = this.graph(notes);
    const upserts = [...notes]
      .filter(([p, t]) => this.known.get(p) !== t)
      .map(([path, text]) => ({ path, mtime: 2, size: text.length, cache: extractMetadata(text) }));
    this.known = notes;
    this.changed?.({ seq: ++this.seq, upserts, removes: [], resolved: g.resolved, unresolved: g.unresolved });
  }
}

let app: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

const settle = async () => {
  for (let i = 0; i < 8; i++) await tick();
  flushSync();
};

async function setup(files: Record<string, string>, start = true) {
  const backend = new FakeBackend(files);
  const index = new FakeIndex(backend);
  const services = createServices(backend, () => [], index);
  await services.vault.load();
  if (start) await services.metadataCache.start();
  return { backend, index, services };
}

async function open(services: Services, path: string) {
  await services.workspace.openFile(services.vault.getFileByPath(path)!);
  await settle();
}

function render(component: typeof BacklinksView, services: Services) {
  app = mount(component, { target: document.body, props: { services, vaultId: "v", state: { get: async () => null, set: async () => undefined } } });
  return settle();
}

const text = () => document.body.textContent ?? "";
const buttons = (cls: string) => [...document.querySelectorAll<HTMLElement>(`button.${cls}`)];

describe("backlinksFor", () => {
  it("sorts by basename, counts links and excludes self-links", async () => {
    const { services } = await setup({
      "Target.md": "self [[Target]]",
      "z/Beta.md": "[[Target]] and [[Target]]",
      "Alpha.md": "see [[Target|alias]]",
      "None.md": "[[Other]]",
      "Other.md": "x",
    });
    const rows = backlinksFor(services.metadataCache, "Target.md");
    expect(rows.map((r) => r.sourcePath)).toEqual(["Alpha.md", "z/Beta.md"]);
    expect(rows.map((r) => r.count)).toEqual([1, 2]);
    expect(rows[1]!.links).toHaveLength(2);
  });

  it("includes embeds", async () => {
    const { services } = await setup({ "T.md": "x", "E.md": "![[T]]" });
    expect(backlinksFor(services.metadataCache, "T.md").map((r) => r.sourcePath)).toEqual(["E.md"]);
  });

  it("returns nothing when no note links to the path", async () => {
    const { services } = await setup({ "T.md": "x", "A.md": "plain" });
    expect(backlinksFor(services.metadataCache, "T.md")).toEqual([]);
  });
});

describe("lineContexts", () => {
  it("slices the link line and truncates to 200 chars", () => {
    const long = `${"x".repeat(300)} [[T]]`;
    const body = `first\n${long}\nlast [[T]]\n`;
    const links = extractMetadata(body).links;
    const ctx = lineContexts(body, links);
    expect(ctx.map((c) => c.line)).toEqual([1, 2]);
    expect(ctx[0]!.text.length).toBe(201);
    expect(ctx[1]!.text).toBe("last [[T]]");
  });

  it("lists a line once even with two links on it", () => {
    const body = "[[A]] and [[B]]";
    expect(lineContexts(body, extractMetadata(body).links)).toHaveLength(1);
  });
});

describe("outgoingFor", () => {
  it("merges by target and flags resolved vs unresolved (embeds included)", async () => {
    const { services } = await setup({
      "A.md": "[[B]] [[B|again]] ![[B]] [[Ghost]] [[#Heading]]",
      "B.md": "x",
    });
    const out = outgoingFor(services.metadataCache, services.vault.getFileByPath("A.md")!);
    expect(out.map((o) => [o.linktext, o.destPath, o.count])).toEqual([
      ["B", "B.md", 3],
      ["Ghost", null, 1],
    ]);
  });
});

describe("unresolvedAggregate", () => {
  it("groups case-insensitively, sorts by total desc then text, lists sources", () => {
    const rows = unresolvedAggregate({
      "a.md": { Ghost: 1, zed: 1 },
      "b.md": { ghost: 2 },
      "c.md": { Alpha: 1 },
    });
    expect(rows.map((r) => [r.linktext, r.total])).toEqual([
      ["Ghost", 3],
      ["Alpha", 1],
      ["zed", 1],
    ]);
    expect(rows[0]!.sources).toEqual([
      { path: "a.md", count: 1 },
      { path: "b.md", count: 2 },
    ]);
  });

  it("is empty when nothing is unresolved", () => {
    expect(unresolvedAggregate({ "a.md": {} })).toEqual([]);
  });
});

describe("Backlinks panel", () => {
  it("shows Indexing... until the index is ready, and No note open without an active file", async () => {
    const { services } = await setup({ "A.md": "x" }, false);
    await render(BacklinksView, services);
    expect(text()).toContain("No note open");
    await open(services, "A.md");
    expect(text()).toContain("Indexing...");
    await services.metadataCache.start();
    await settle();
    expect(text()).toContain("No backlinks found");
  });

  it("lists backlinks for the active note and opens the source on click", async () => {
    const { services } = await setup({ "A.md": "[[B]]", "B.md": "x" });
    await open(services, "B.md");
    await render(BacklinksView, services);
    expect(buttons("name").map((b) => b.textContent)).toEqual(["A"]);
    buttons("name")[0]!.click();
    await settle();
    expect(services.workspace.getActiveFile()?.path).toBe("A.md");
  });

  it("expands to line context and clicking it opens at that line", async () => {
    const { services } = await setup({ "A.md": "intro\nsee [[B]] here\n", "B.md": "x" });
    await open(services, "B.md");
    await render(BacklinksView, services);
    document.querySelector<HTMLElement>("button.twisty")!.click();
    await settle();
    const ctx = document.querySelector<HTMLElement>(".lattice-links-context button")!;
    expect(ctx.textContent).toBe("see [[B]] here");
    ctx.click();
    await settle();
    expect(services.workspace.getActiveFile()?.path).toBe("A.md");
  });

  it("renders hostile link text as text, not HTML", async () => {
    const { services } = await setup({ "<img src=x onerror=alert(1)>.md": "[[B]]", "B.md": "x" });
    await open(services, "B.md");
    await render(BacklinksView, services);
    expect(document.querySelector("img")).toBeNull();
    expect(text()).toContain("<img src=x");
  });

  it("updates live when another note starts linking here", async () => {
    const { services, backend, index } = await setup({ "A.md": "nothing", "B.md": "x" });
    await open(services, "B.md");
    await render(BacklinksView, services);
    expect(text()).toContain("No backlinks found");
    backend.externalWrite("A.md", "now [[B]]");
    index.sync();
    await settle();
    expect(buttons("name").map((b) => b.textContent)).toEqual(["A"]);
  });
});

describe("Outgoing links panel", () => {
  it("shows resolved and unresolved targets and follows the active note", async () => {
    const { services } = await setup({ "A.md": "[[B]] [[Ghost]]", "B.md": "[[A]]" });
    await open(services, "A.md");
    await render(OutgoingLinksView, services);
    expect(buttons("name").map((b) => [b.textContent, b.dataset.status])).toEqual([
      ["B", "resolved"],
      ["Ghost", "unresolved"],
    ]);
    await open(services, "B.md");
    expect(buttons("name").map((b) => b.textContent)).toEqual(["A"]);
  });

  it("clicking an unresolved link creates and opens the note without rewriting the source", async () => {
    const { services, backend } = await setup({ "A.md": "[[Ghost]]" });
    await open(services, "A.md");
    await render(OutgoingLinksView, services);
    buttons("name")[0]!.click();
    await settle();
    expect(backend.files.get("Ghost.md")?.text).toBe("");
    expect(services.workspace.getActiveFile()?.path).toBe("Ghost.md");
    expect(backend.count("write:A.md")).toBe(0);
  });
});

describe("Unresolved links panel", () => {
  it("aggregates the vault and Create note removes the row via the index delta", async () => {
    const { services, backend, index } = await setup({ "A.md": "[[B]] [[Ghost]]", "B.md": "[[Ghost]]" });
    await render(UnresolvedLinksView, services);
    expect(document.querySelector('[data-testid="unresolved-name"]')?.textContent).toBe("Ghost");
    expect(document.querySelector('[data-testid="unresolved-total"]')?.textContent).toBe("2");
    document.querySelector<HTMLElement>("button.action")!.click();
    await settle();
    expect(backend.files.has("Ghost.md")).toBe(true);
    index.sync();
    await settle();
    expect(text()).toContain("No unresolved links");
    expect(backend.count("write:A.md")).toBe(0);
  });

  it("refuses to create a note outside the vault", async () => {
    const { services, backend } = await setup({ "A.md": "[[../escape]]" });
    await render(UnresolvedLinksView, services);
    document.querySelector<HTMLElement>("button.action")?.click();
    await settle();
    expect([...backend.files.keys()]).toEqual(["A.md"]);
  });
});
