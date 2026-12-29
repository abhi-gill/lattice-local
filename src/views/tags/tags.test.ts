import { afterEach, describe, expect, it } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { extractMetadata } from "../../editor/grammar/extract";
import type { IndexChanged, IndexChunk } from "../../ipc/types";
import { createServices } from "../../app/services";
import type { IndexBackend } from "../../model/MetadataCache";
import { FakeBackend } from "../../model/testing-backend";
import TagsView from "./TagsView.svelte";
import { buildTagTree, filesForTag, filesForTags } from "./tags-model";

class FakeIndex implements IndexBackend {
  seq = 0;
  private changed: ((d: IndexChanged) => void) | null = null;
  private known = new Map<string, string>();
  constructor(private readonly files: FakeBackend) {}
  private notes(): Map<string, string> {
    return new Map([...this.files.files].filter(([p]) => p.endsWith(".md")).map(([p, f]) => [p, f.text]));
  }
  async snapshot(onChunk: (c: IndexChunk) => void): Promise<void> {
    const notes = this.notes();
    this.known = notes;
    onChunk({ kind: "files", files: [...notes].map(([path, text]) => ({ path, mtime: 1, size: text.length, cache: extractMetadata(text) })) });
    onChunk({ kind: "graph", resolved: {}, unresolved: {} });
    onChunk({ kind: "done", seq: this.seq });
  }
  async onChanged(h: (d: IndexChanged) => void): Promise<() => void> {
    this.changed = h;
    return () => (this.changed = null);
  }
  async onReady(): Promise<() => void> {
    return () => undefined;
  }
  sync(): void {
    const notes = this.notes();
    const upserts = [...notes]
      .filter(([p, t]) => this.known.get(p) !== t)
      .map(([path, text]) => ({ path, mtime: 2, size: text.length, cache: extractMetadata(text) }));
    this.known = notes;
    this.changed?.({ seq: ++this.seq, upserts, removes: [], resolved: {}, unresolved: {} });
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
async function render(services: Awaited<ReturnType<typeof setup>>["services"]) {
  app = mount(TagsView, { target: document.body, props: { services, vaultId: "v", state: { get: async () => null, set: async () => undefined } } });
  await settle();
}
const rows = () => [...document.querySelectorAll('[data-testid="tag-row"]')].map((r) => r.textContent?.replace(/\s+/g, " ").trim());
const results = () => [...document.querySelectorAll('[data-testid="tags-results"] button.name')].map((b) => b.textContent);

describe("buildTagTree", () => {
  it("nests by / and computes own and aggregate counts", () => {
    const tree = buildTagTree({ "#project": 1, "#project/alpha": 2, "#project/beta": 3, "#solo": 1 });
    expect(tree.map((n) => [n.name, n.self, n.total])).toEqual([["project", 1, 6], ["solo", 1, 1]]);
    expect(tree[0]!.children.map((n) => [n.name, n.self, n.total])).toEqual([["beta", 3, 3], ["alpha", 2, 2]]);
  });

  it("creates implicit parents with self 0", () => {
    const tree = buildTagTree({ "#a/b/c": 2 });
    expect(tree[0]).toMatchObject({ name: "a", tag: "#a", self: 0, total: 2 });
    expect(tree[0]!.children[0]!.children[0]).toMatchObject({ name: "c", tag: "#a/b/c", self: 2 });
  });

  it("merges case-insensitively with first-seen casing and sorts by total then name", () => {
    const tree = buildTagTree({ "#Foo": 1, "#foo": 2, "#bar": 3, "#aaa": 3 });
    expect(tree.map((n) => [n.name, n.total])).toEqual([["aaa", 3], ["bar", 3], ["Foo", 3]]);
  });

  it("is empty for no tags", () => {
    expect(buildTagTree({})).toEqual([]);
  });
});

describe("filters", () => {
  const src = {
    getTags: () => ({ "#a": 1, "#a/b": 1, "#c": 2 }),
    getFilesWithTag: (t: string) => ({ "#a": ["1.md"], "#a/b": ["2.md", "3.md"], "#c": ["2.md", "4.md"] })[t.toLowerCase()] ?? [],
  };
  it("includes descendant tags", () => {
    expect(filesForTag(src, "#a")).toEqual(["1.md", "2.md", "3.md"]);
    expect(filesForTag(src, "a/b")).toEqual(["2.md", "3.md"]);
  });
  it("ANDs multiple selected tags", () => {
    expect(filesForTags(src, ["#a", "#c"])).toEqual(["2.md"]);
    expect(filesForTags(src, [])).toEqual([]);
  });
});

describe("Tags panel", () => {
  it("shows Indexing... until ready", async () => {
    const { services } = await setup({ "A.md": "#x" }, false);
    await render(services);
    expect(document.body.textContent).toContain("Indexing...");
    await services.metadataCache.start();
    await settle();
    expect(rows()).toEqual(["x 1"]);
  });

  it("lists nested tags, filters notes by selection and clears", async () => {
    const { services } = await setup({
      "A.md": "---\ntags: [alpha]\n---\n#alpha/beta body",
      "B.md": "#alpha and #other",
      "C.md": "#other",
    });
    await render(services);
    expect(rows()[0]).toContain("alpha");
    const nameBtn = (n: string) => [...document.querySelectorAll<HTMLButtonElement>("button.name")].find((b) => b.textContent === n)!;
    nameBtn("alpha").click();
    await settle();
    expect(results()).toEqual(["A", "B"]);
    nameBtn("other").click();
    await settle();
    expect(results()).toEqual(["B"]);
    document.querySelector<HTMLButtonElement>(".lattice-tags-clear")!.click();
    await settle();
    expect(document.querySelector('[data-testid="tags-results"]')).toBeNull();
  });

  it("updates live on index deltas", async () => {
    const { services, backend, index } = await setup({ "A.md": "#one" });
    await render(services);
    expect(rows()).toHaveLength(1);
    backend.externalWrite("A.md", "#one #two");
    index.sync();
    await settle();
    expect(rows()).toHaveLength(2);
  });

  it("opens a result note on click", async () => {
    const { services } = await setup({ "A.md": "#x" });
    await render(services);
    document.querySelector<HTMLButtonElement>("button.name")!.click();
    await settle();
    document.querySelector<HTMLButtonElement>('[data-testid="tags-results"] button.name')!.click();
    await settle();
    expect(services.workspace.getActiveFile()?.path).toBe("A.md");
  });

  it("collapses children and shows the empty state", async () => {
    const { services } = await setup({ "A.md": "#p/q" });
    await render(services);
    expect(rows()).toHaveLength(2);
    document.querySelector<HTMLButtonElement>("button.twisty")!.click();
    await settle();
    expect(rows()).toHaveLength(1);
    const e = await setup({ "A.md": "none" });
    unmount(app!);
    document.body.replaceChildren();
    await render(e.services);
    expect(document.body.textContent).toContain("No tags found");
  });
});
