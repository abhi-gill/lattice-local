import { describe, it, expect, afterEach, beforeAll } from "vitest";
import { CompletionContext, type Completion, type CompletionResult } from "@codemirror/autocomplete";
import type { EditorView } from "@codemirror/view";
import { extractMetadata } from "../grammar/extract";
import { markdownExtensions } from "../grammar";
import { baseExtensions } from "../extensions";
import { makeView } from "../testing";
import { FakeBackend } from "../../model/testing-backend";
import { MetadataCache, resolveLinkpath, type IndexBackend } from "../../model/MetadataCache";
import { Vault } from "../../model/Vault";
import { headingSource, tagSource, wikilinkSource, type AutocompleteDeps } from "./autocomplete";
import { sourcePathFacet } from "./wikilink-display";

const NOTES: Record<string, string> = {
  "A.md": "# A\n",
  "B.md": "---\naliases: [Bee, Buzzer]\ntags: [alpha]\n---\n# Intro\n\n## Deep Dive\npara ^blk-9\n\n#project #alpha\n",
  "Folder/B.md": "# Other B\n",
  "Folder/Cat.md": "#project/x\n",
};

function indexOf(notes: Record<string, string>): IndexBackend {
  return {
    async snapshot(onChunk) {
      const paths = Object.keys(notes);
      const files = paths.map((path) => ({ path, mtime: 1, size: notes[path]!.length, cache: extractMetadata(notes[path]!) }));
      const resolved: Record<string, Record<string, number>> = {};
      const unresolved: Record<string, Record<string, number>> = {};
      for (const f of files) {
        for (const l of f.cache.links) {
          const dest = resolveLinkpath(paths, l.link, f.path);
          ((dest ? resolved : unresolved)[f.path] ??= {})[dest ?? l.link] = 1;
        }
      }
      onChunk({ kind: "files", files });
      onChunk({ kind: "graph", resolved, unresolved });
      onChunk({ kind: "done", seq: 0 });
    },
    async onChanged() {
      return () => undefined;
    },
    async onReady() {
      return () => undefined;
    },
  };
}

let deps: AutocompleteDeps;
beforeAll(async () => {
  const vault = new Vault(new FakeBackend(NOTES));
  await vault.load();
  const metadataCache = new MetadataCache(vault, indexOf(NOTES));
  await metadataCache.hydrate();
  deps = { vault, metadataCache, getSourcePath: (s) => s.facet(sourcePathFacet) };
});

let view: EditorView | null = null;
afterEach(() => {
  view?.destroy();
  view = null;
});

/** Doc with `|` marking the cursor. */
function at(doc: string, source = "A.md"): EditorView {
  const cursor = doc.indexOf("|");
  const text = doc.slice(0, cursor) + doc.slice(cursor + 1);
  view = makeView(text, {
    selection: { anchor: cursor },
    extensions: baseExtensions({ markdownExtensions, extra: [sourcePathFacet.of(source)] }),
  });
  return view;
}

function run(src: ReturnType<typeof wikilinkSource>, v: EditorView): CompletionResult | null {
  return src(new CompletionContext(v.state, v.state.selection.main.head, false)) as CompletionResult | null;
}
const labels = (r: CompletionResult | null) => (r ? r.options.map((o) => o.label) : []);
function accept(v: EditorView, r: CompletionResult, label: string): void {
  const o = r.options.find((x) => x.label === label) as Completion;
  (o.apply as (v: EditorView, c: Completion, from: number, to: number) => void)(v, o, r.from, v.state.selection.main.head);
}

describe("wikilinkSource", () => {
  it("[[ lists all notes with filter:false", () => {
    const v = at("see [[|");
    const r = run(wikilinkSource(deps), v);
    expect(r?.filter).toBe(false);
    expect(labels(r).sort()).toEqual(["A", "B", "B", "Cat"]);
  });
  it("ranks by fuzzy match on basename and path", () => {
    const v = at("[[Fo|");
    const r = run(wikilinkSource(deps), v);
    expect(r?.options.some((o) => o.detail === "Folder/B.md")).toBe(true);
    expect(r?.options.some((o) => o.detail === "A.md")).toBe(false);
  });
  it("accepting inserts the shortest unique text, closes ]] and moves the cursor after it", () => {
    const v = at("[[Fo|");
    const r = run(wikilinkSource(deps), v)!;
    const o = r.options.find((x) => x.detail === "Folder/B.md")!;
    (o.apply as (v: EditorView, c: Completion, f: number, t: number) => void)(v, o, r.from, v.state.selection.main.head);
    expect(v.state.doc.toString()).toBe("[[Folder/B]]");
    expect(v.state.selection.main.head).toBe(12);
  });
  it("a unique basename inserts just the basename", () => {
    const v = at("[[Ca|");
    const r = run(wikilinkSource(deps), v)!;
    accept(v, r, "Cat");
    expect(v.state.doc.toString()).toBe("[[Cat]]");
  });
  it("does not duplicate ]] that is already after the cursor", () => {
    const v = at("x [[Ca|]] y");
    const r = run(wikilinkSource(deps), v)!;
    accept(v, r, "Cat");
    expect(v.state.doc.toString()).toBe("x [[Cat]] y");
    expect(v.state.selection.main.head).toBe(9);
  });
  it("an alias match inserts [[Target|Alias]]", () => {
    const v = at("[[Buz|");
    const r = run(wikilinkSource(deps), v)!;
    expect(labels(r)).toContain("Buzzer");
    accept(v, r, "Buzzer");
    expect(v.state.doc.toString()).toBe("[[B|Buzzer]]");
  });
  it("no matches or no [[ context returns null", () => {
    expect(run(wikilinkSource(deps), at("[[zzzzqq|"))).toBeNull();
    expect(run(wikilinkSource(deps), at("plain text|"))).toBeNull();
    expect(run(wikilinkSource(deps), at("[[Note|alias|"))).toBeNull();
  });
  it("is silent inside inline code, fenced code and frontmatter", () => {
    expect(run(wikilinkSource(deps), at("`[[Fo|`"))).toBeNull();
    expect(run(wikilinkSource(deps), at("```\n[[Fo|\n```"))).toBeNull();
    expect(run(wikilinkSource(deps), at("---\ntitle: [[Fo|\n---\n"))).toBeNull();
  });
  it("an empty vault closes the popup without error", async () => {
    const vault = new Vault(new FakeBackend({}));
    await vault.load();
    const empty = new MetadataCache(vault, indexOf({}));
    await empty.hydrate();
    const v = at("[[|");
    expect(run(wikilinkSource({ vault, metadataCache: empty, getSourcePath: () => "A.md" }), v)).toBeNull();
  });
});

describe("headingSource", () => {
  it("[[B# lists headings and inserts Note#Heading", () => {
    const v = at("[[B#|");
    const r = run(headingSource(deps), v)!;
    expect(labels(r)).toEqual(["Intro", "Deep Dive"]);
    accept(v, r, "Deep Dive");
    expect(v.state.doc.toString()).toBe("[[B#Deep Dive]]");
  });
  it("[[B#^ lists block ids", () => {
    const v = at("[[B#^|");
    const r = run(headingSource(deps), v)!;
    expect(labels(r)).toEqual(["blk-9"]);
    accept(v, r, "blk-9");
    expect(v.state.doc.toString()).toBe("[[B#^blk-9]]");
  });
  it("[[# lists headings of the current note", () => {
    const v = at("[[#|", "B.md");
    expect(labels(run(headingSource(deps), v))).toEqual(["Intro", "Deep Dive"]);
  });
  it("filters headings by the typed query", () => {
    const v = at("[[B#dee|");
    expect(labels(run(headingSource(deps), v))).toEqual(["Deep Dive"]);
  });
  it("unknown note yields nothing", () => {
    expect(run(headingSource(deps), at("[[Nope#|"))).toBeNull();
  });
});

describe("tagSource", () => {
  it("# at a tag boundary lists known tags, accepting inserts the tag without trailing space", () => {
    const v = at("text #pro|");
    const r = run(tagSource(deps), v)!;
    expect(labels(r)).toContain("#project");
    const o = r.options.find((x) => x.label === "#project")!;
    expect(o.apply).toBe("#project");
    expect(r.from).toBe(5);
  });
  it("lists nested and all tags for a bare #", () => {
    const r = run(tagSource(deps), at("#|"));
    expect(labels(r)).toEqual(expect.arrayContaining(["#alpha", "#project", "#project/x"]));
  });
  it("an ATX heading marker (# followed by space) shows nothing", () => {
    expect(run(tagSource(deps), at("# |"))).toBeNull();
    expect(run(tagSource(deps), at("## |"))).toBeNull();
  });
  it("a # in the middle of a word is not a tag boundary", () => {
    expect(run(tagSource(deps), at("foo#ba|"))).toBeNull();
  });
  it("is silent in code", () => {
    expect(run(tagSource(deps), at("`#pro|`"))).toBeNull();
  });
  it("frontmatter tags: completes plain names", () => {
    const r = run(tagSource(deps), at("---\ntags: [al|\n---\n"));
    expect(labels(r)).toEqual(["alpha"]);
    const l = run(tagSource(deps), at("---\ntags:\n  - pro|\n---\n"));
    expect(labels(l)).toContain("project");
  });
});
