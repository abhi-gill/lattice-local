import { describe, expect, it } from "vitest";
import { FakeBackend } from "./testing-backend";
import { splitName } from "./TFile";
import { TFile, TFolder, Vault } from "./Vault";

async function setup(initial: Record<string, string> = { "a/b.md": "hello", "a/c.txt": "x", "z.md": "z", ".hidden": "h" }) {
  const backend = new FakeBackend(initial);
  const vault = new Vault(backend);
  await vault.load();
  const events: string[] = [];
  for (const n of ["create", "modify", "delete", "rename"]) {
    vault.on(n, (f: TFile | TFolder, old?: string) => events.push(`${n}:${f.path}${old ? `<${old}` : ""}`));
  }
  return { backend, vault, events };
}

describe("Vault tree", () => {
  it("builds the tree and returns stable identity", async () => {
    const { vault } = await setup();
    const f = vault.getFileByPath("a/b.md");
    expect(f).toBeInstanceOf(TFile);
    expect(vault.getFileByPath("a/b.md")).toBe(f);
    expect(vault.getAbstractFileByPath("a")).toBeInstanceOf(TFolder);
    expect(vault.getAbstractFileByPath("nope")).toBeNull();
    expect(vault.getFolderByPath("a")?.children.length).toBe(2);
    expect(vault.getFileByPath("a/b.md")?.parent).toBe(vault.getFolderByPath("a"));
    expect(vault.getRoot().isRoot()).toBe(true);
  });

  it("filters markdown files sorted by path and is case-sensitive", async () => {
    const { vault } = await setup();
    expect(vault.getMarkdownFiles().map((f) => f.path)).toEqual(["a/b.md", "z.md"]);
    expect(vault.getFiles().length).toBe(4);
    expect(vault.getFileByPath("A/B.md")).toBeNull();
  });

  it("splits basename and extension on the final dot only", () => {
    expect(splitName("a.b.md")).toEqual({ basename: "a.b", extension: "md" });
    expect(splitName(".hidden")).toEqual({ basename: ".hidden", extension: "" });
    const f = new TFile("x/y.tar.gz", { ctime: 0, mtime: 0, size: 0 });
    expect(f.basename).toBe("y.tar");
    expect(f.extension).toBe("gz");
  });
});

describe("Vault.applyChanges", () => {
  it("created adds a file and fires create; known path is a no-op", async () => {
    const { vault, events } = await setup();
    await vault.applyChanges({ changes: [{ path: "n.md", kind: "created" }], overflow: false });
    expect(vault.getFileByPath("n.md")).not.toBeNull();
    await vault.applyChanges({ changes: [{ path: "n.md", kind: "created" }], overflow: false });
    expect(events).toEqual(["create:n.md"]);
  });

  it("modified fires modify", async () => {
    const { vault, events } = await setup();
    await vault.applyChanges({ changes: [{ path: "z.md", kind: "modified" }], overflow: false });
    expect(events).toEqual(["modify:z.md"]);
  });

  it("deleted removes the file and fires delete", async () => {
    const { vault, events } = await setup();
    await vault.applyChanges({ changes: [{ path: "z.md", kind: "deleted" }], overflow: false });
    expect(vault.getFileByPath("z.md")).toBeNull();
    expect(events).toEqual(["delete:z.md"]);
  });

  it("renamed re-paths the same object and fires rename(file, old)", async () => {
    const { vault, events } = await setup();
    const f = vault.getFileByPath("a/b.md");
    await vault.applyChanges({ changes: [{ path: "q/b2.md", kind: "renamed", from: "a/b.md" }], overflow: false });
    expect(vault.getFileByPath("q/b2.md")).toBe(f);
    expect(f?.basename).toBe("b2");
    expect(vault.getFileByPath("a/b.md")).toBeNull();
    expect(events).toEqual(["rename:q/b2.md<a/b.md"]);
  });

  it("overflow reloads the tree and fires create/delete diffs", async () => {
    const { vault, backend, events } = await setup();
    const keep = vault.getFileByPath("z.md");
    backend.files.delete("a/c.txt");
    backend.externalWrite("new.md", "n");
    await vault.applyChanges({ changes: [], overflow: true });
    expect(events).toContain("delete:a/c.txt");
    expect(events).toContain("create:new.md");
    expect(vault.getFileByPath("z.md")).toBe(keep);
  });

  it("ignores unknown kinds and invalid paths", async () => {
    const { vault, events } = await setup();
    await vault.applyChanges({
      changes: [
        { path: "../evil.md", kind: "created" },
        { path: "", kind: "created" },
        { path: "/abs.md", kind: "created" },
        { path: "z.md", kind: "weird" },
      ],
      overflow: false,
    });
    expect(events).toEqual([]);
    expect(vault.getFiles().length).toBe(4);
  });
});

describe("Vault operations", () => {
  it("create adds the file, and the watcher echo does not duplicate", async () => {
    const { vault, events } = await setup();
    const f = await vault.create("n/new.md", "t");
    expect(vault.getFileByPath("n/new.md")).toBe(f);
    await vault.applyChanges({ changes: [{ path: "n/new.md", kind: "created" }], overflow: false });
    expect(events).toEqual(["create:n/new.md"]);
    await expect(vault.create("../x.md", "")).rejects.toThrow();
  });

  it("read caches sha, modify writes with it, cachedRead skips the backend", async () => {
    const { vault, backend } = await setup();
    const f = vault.getFileByPath("z.md")!;
    expect(await vault.read(f)).toBe("z");
    expect(vault.shaOf("z.md")).toBe(backend.sha("z.md"));
    await vault.modify(f, "zz");
    expect(backend.files.get("z.md")?.text).toBe("zz");
    expect(vault.shaOf("z.md")).toBe(backend.sha("z.md"));
    const reads = backend.count("read:");
    expect(await vault.cachedRead(f)).toBe("zz");
    expect(backend.count("read:")).toBe(reads);
  });

  it("modify with a stale sha surfaces the backend error", async () => {
    const { vault, backend } = await setup();
    const f = vault.getFileByPath("z.md")!;
    await vault.read(f);
    backend.externalWrite("z.md", "other");
    await expect(vault.modify(f, "mine")).rejects.toThrow(/changed on disk/);
  });

  it("trash removes and fires delete", async () => {
    const { vault, events } = await setup();
    await vault.trash(vault.getFileByPath("z.md")!);
    expect(vault.getFileByPath("z.md")).toBeNull();
    expect(events).toEqual(["delete:z.md"]);
  });

  it("rename calls the backend and fires rename", async () => {
    const { vault, backend, events } = await setup();
    const f = vault.getFileByPath("z.md")!;
    await vault.rename(f, "y.md");
    expect(backend.calls).toContain("rename:z.md:y.md");
    expect(f.path).toBe("y.md");
    expect(events).toEqual(["rename:y.md<z.md"]);
  });

  it("renaming a folder re-paths its descendants", async () => {
    const { vault } = await setup();
    const folder = vault.getFolderByPath("a")!;
    const child = vault.getFileByPath("a/b.md")!;
    await vault.applyChanges({ changes: [{ path: "m", kind: "renamed", from: "a" }], overflow: false });
    expect(folder.path).toBe("m");
    expect(child.path).toBe("m/b.md");
    expect(vault.getFileByPath("m/b.md")).toBe(child);
  });

  it("start() follows backend change batches", async () => {
    const { vault, backend, events } = await setup();
    await vault.start();
    backend.emit({ changes: [{ path: "w.md", kind: "created" }], overflow: false });
    await Promise.resolve();
    expect(events).toContain("create:w.md");
    vault.dispose();
  });
});
