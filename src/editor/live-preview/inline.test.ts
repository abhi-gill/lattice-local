import { describe, it, expect, afterEach } from "vitest";
import type { EditorView } from "@codemirror/view";
import { baseExtensions } from "../extensions";
import { markdownExtensions } from "../grammar";
import { decoSnapshot, makeView, selectAt, visibleText } from "../testing";
import { livePreview } from "./index";
import { markersAlwaysHidden, touches } from "./reveal";
import { EditorSelection } from "@codemirror/state";

let view: EditorView | null = null;
afterEach(() => {
  view?.destroy();
  view = null;
});

function open(text: string, cursor = 0, extra: unknown[] = []): EditorView {
  view = makeView(text, {
    extensions: baseExtensions({ markdownExtensions, extra: [livePreview(), ...(extra as never[])] }),
    selection: { anchor: cursor },
  });
  return view;
}
const replaced = (v: EditorView) => decoSnapshot(v).filter((d) => d.kind === "replace");
const classes = (v: EditorView) => decoSnapshot(v).filter((d) => d.cls).map((d) => `${d.cls}@${d.from}-${d.to}`);

describe("touches", () => {
  const sel = (a: number, b = a) => EditorSelection.create([EditorSelection.range(a, b)]);
  it("is inclusive at both construct boundaries", () => {
    expect(touches(sel(5), 5, 10)).toBe(true);
    expect(touches(sel(10), 5, 10)).toBe(true);
    expect(touches(sel(4), 5, 10)).toBe(false);
    expect(touches(sel(11), 5, 10)).toBe(false);
  });
  it("any range counts, and a selection overlapping from outside counts", () => {
    expect(touches(EditorSelection.create([EditorSelection.cursor(0), EditorSelection.cursor(7)], 0), 5, 10)).toBe(true);
    expect(touches(sel(0, 6), 5, 10)).toBe(true);
  });
});

describe("headings", () => {
  it("hides the marker and space with the cursor elsewhere, keeps the line class", () => {
    const v = open("# Title\nbody", 9);
    expect(decoSnapshot(v).some((d) => d.kind === "line" && d.cls === "cm-h1" && d.from === 0)).toBe(true);
    expect(replaced(v).map((d) => [d.from, d.to])).toEqual([[0, 2]]);
    expect(visibleText(v)).toBe("Title\nbody");
  });
  it("reveals on the heading line but still applies the line class", () => {
    const v = open("# Title\nbody", 3);
    expect(replaced(v)).toEqual([]);
    expect(decoSnapshot(v).some((d) => d.kind === "line" && d.cls === "cm-h1")).toBe(true);
  });
  it("levels 1-6 get cm-hN", () => {
    const v = open("### Three\n###### Six\n", 20);
    const lines = decoSnapshot(v).filter((d) => d.kind === "line").map((d) => d.cls);
    expect(lines).toEqual(["cm-h3", "cm-h6"]);
  });
  it("a closing # run hides with the space before it", () => {
    const v = open("# T #\nx", 7);
    expect(visibleText(v)).toBe("T\nx");
  });
});

describe("emphasis family", () => {
  it.each([
    ["**bold**", "cm-strong", 2],
    ["*em*", "cm-em", 1],
    ["~~s~~", "cm-strike", 2],
    ["==h==", "cm-highlight", 2],
  ])("%s gets %s and hides its markers when inactive", (src, cls, n) => {
    const v = open(`${src}\nz`, src.length + 2);
    expect(classes(v).some((c) => c.startsWith(cls))).toBe(true);
    expect(replaced(v).map((d) => d.to - d.from)).toEqual([n, n]);
    expect(visibleText(v)).toBe(src.slice(n, src.length - n) + "\nz");
  });
  it("touching at either boundary or inside reveals", () => {
    for (const pos of [0, 4, 8]) {
      const v = open("**bold**\nz", pos);
      expect(replaced(v)).toEqual([]);
      v.destroy();
    }
    view = null;
  });
  it("leaving hides again", () => {
    const v = open("**bold**\nz", 4);
    expect(replaced(v)).toEqual([]);
    selectAt(v, 10);
    expect(replaced(v).length).toBe(2);
  });
});

describe("inline code", () => {
  it("styles content and hides backticks when inactive", () => {
    const v = open("`x`\nz", 5);
    expect(classes(v).some((c) => c.startsWith("cm-code"))).toBe(true);
    expect(visibleText(v)).toBe("x\nz");
  });
});

describe("blockquote", () => {
  it("per-line cm-quote; the line decides marker reveal", () => {
    const v = open("> a\n> b\nc", 5);
    expect(decoSnapshot(v).filter((d) => d.cls === "cm-quote").map((d) => d.from)).toEqual([0, 4]);
    // Cursor on line 2: its marker shows, line 1 marker is hidden.
    expect(replaced(v).map((d) => d.from)).toEqual([0]);
  });
});

describe("links and images", () => {
  it("hides brackets and url when inactive, styles text", () => {
    const v = open("[text](http://x.y)\nz", 20);
    expect(classes(v).some((c) => c.startsWith("cm-link"))).toBe(true);
    expect(visibleText(v)).toBe("text\nz");
  });
  it("cursor within reveals everything", () => {
    const v = open("[text](http://x.y)\nz", 3);
    expect(visibleText(v)).toBe("[text](http://x.y)\nz");
  });
  it("images become a chip widget (no loading) when inactive", () => {
    const v = open("![alt](a/b/pic.png)\nz", 21);
    expect(decoSnapshot(v).some((d) => d.widget === "ImageChipWidget")).toBe(true);
    selectAt(v, 3);
    expect(decoSnapshot(v).some((d) => d.widget === "ImageChipWidget")).toBe(false);
  });
});

describe("tags and wikilinks", () => {
  it("styles #tags", () => {
    const v = open("a #tag b", 0);
    expect(classes(v)).toContain("cm-tag@2-6");
  });
  it("wikilink hides brackets; alias hides the target", () => {
    const v = open("[[Note|Shown]]\nz", 16);
    expect(visibleText(v)).toBe("Shown\nz");
    selectAt(v, 3);
    expect(visibleText(v)).toBe("[[Note|Shown]]\nz");
  });
});

describe("invariants", () => {
  it("never alters the document", () => {
    const text = "# T\n**b** *i* `c` [l](u) ==h== ~~s~~ #t [[w]]\n> q\n- li\n";
    const v = open(text, 0);
    selectAt(v, 20);
    expect(v.state.doc.toString()).toBe(text);
  });
  it("no block decorations and no replace spans a line break", () => {
    const text = "# T\n**b**\n> q\n- [ ] t\n---\n![a](b.png)\n";
    const v = open(text, text.length);
    const snap = decoSnapshot(v);
    expect(snap.some((d) => d.block)).toBe(false);
    for (const d of snap.filter((d) => d.kind === "replace")) expect(text.slice(d.from, d.to)).not.toMatch(/\n/);
  });
  it("reading mode hides markers even when touched", () => {
    const v = open("**bold**\nz", 4, [markersAlwaysHidden.of(true)]);
    expect(replaced(v).length).toBe(2);
  });
  it("is viewport-bounded on a 5,000-line document", () => {
    const text = Array.from({ length: 5000 }, (_, i) => `## H${i} **b** \`c\``).join("\n");
    const v = open(text, 0);
    expect(decoSnapshot(v).length).toBeLessThan(1500);
  });
});
