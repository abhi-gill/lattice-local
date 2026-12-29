import { beforeEach, describe, expect, it, vi } from "vitest";
import { extractMetadata } from "../../editor/grammar/extract";
import type { IndexChanged, IndexChunk } from "../../ipc/types";
import { MetadataCache, type IndexBackend } from "../../model/MetadataCache";
import { Vault } from "../../model/Vault";
import { FakeBackend } from "../../model/testing-backend";
import { MetadataCacheFacade } from "./metadata-facade";

const NOTE_A = `---\ntitle: A\n---\n# Heading One\n[[b]]\n`;
const NOTE_B = `# B\n`;

/** A tiny IndexBackend that serves one snapshot (two notes, real extracted caches) then idles. */
class FakeIndex implements IndexBackend {
  async snapshot(onChunk: (chunk: IndexChunk) => void): Promise<void> {
    onChunk({
      kind: "files",
      files: [
        { path: "a.md", mtime: 1, size: NOTE_A.length, cache: extractMetadata(NOTE_A) },
        { path: "b.md", mtime: 1, size: NOTE_B.length, cache: extractMetadata(NOTE_B) },
      ],
    });
    onChunk({ kind: "graph", resolved: { "a.md": { "b.md": 1 } }, unresolved: {} });
    onChunk({ kind: "done", seq: 1 });
  }
  changed: ((d: IndexChanged) => void) | null = null;
  ready: ((r: { seq: number }) => void) | null = null;
  async onChanged(handler: (d: IndexChanged) => void): Promise<() => void> {
    this.changed = handler;
    return () => {
      this.changed = null;
    };
  }
  async onReady(handler: (r: { seq: number }) => void): Promise<() => void> {
    this.ready = handler;
    return () => {
      this.ready = null;
    };
  }
}

async function makeFacade(): Promise<{ facade: MetadataCacheFacade; mc: MetadataCache; vault: Vault }> {
  const vault = new Vault(new FakeBackend({ "a.md": NOTE_A, "b.md": NOTE_B }));
  await vault.load();
  const mc = new MetadataCache(vault, new FakeIndex());
  await mc.start();
  return { facade: new MetadataCacheFacade(mc), mc, vault };
}

describe("MetadataCacheFacade over the Phase 1 model MetadataCache", () => {
  it("getFileCache returns the frontmatter/headings/links from the model", async () => {
    const { facade } = await makeFacade();
    const cache = facade.getFileCache({ path: "a.md" });
    expect(cache).not.toBeNull();
    expect(cache!.frontmatter?.title).toBe("A");
    expect(cache!.headings.map((h) => h.heading)).toContain("Heading One");
    expect(cache!.links.map((l) => l.link)).toContain("b");
  });

  it("getFirstLinkpathDest resolves a linkpath to a TFile in the vault", async () => {
    const { facade } = await makeFacade();
    const dest = facade.getFirstLinkpathDest("b", "a.md");
    expect(dest?.path).toBe("b.md");
  });

  it("fileToLinktext returns the shortest text resolving back to the file", async () => {
    const { facade, vault } = await makeFacade();
    const b = vault.getFileByPath("b.md")!;
    expect(facade.fileToLinktext(b, "a.md")).toBe("b");
  });

  it("exposes resolvedLinks / unresolvedLinks", async () => {
    const { facade } = await makeFacade();
    expect(facade.resolvedLinks["a.md"]).toEqual({ "b.md": 1 });
    // The model pre-seeds an empty per-file bucket; "a.md" has no unresolved links.
    expect(facade.unresolvedLinks["a.md"]).toEqual({});
  });

  it("on(...) wires a detachable listener the model delivers, and offref detaches it", async () => {
    const { facade, mc } = await makeFacade();
    const cb = vi.fn();
    const ref = facade.on("resolved", cb);
    mc.trigger("resolved");
    expect(cb).toHaveBeenCalledTimes(1);
    facade.offref(ref);
    mc.trigger("resolved");
    expect(cb).toHaveBeenCalledTimes(1);
  });
});

// Keep the imports honest: both notes must parse without a frontmatter error.
beforeEach(() => {
  expect(extractMetadata(NOTE_A).frontmatterError).toBe(false);
});
