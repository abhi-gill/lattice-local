import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { afterEach, describe, expect, it, vi } from "vitest";
import { EditorView } from "@codemirror/view";
import { setActiveEditor, notifyEditorUpdate, getActiveEditor, clearActiveEditor, onActiveEditorChange } from "../../app/active-editor";
import { markdownExtensions } from "../../editor/grammar";
import { makeState, makeView } from "../../editor/testing";
import { cleanHeadingText, createOutlineTracker, jumpToHeading, outlineFromState, type OutlineSnapshot } from "./outline";

const ext = [markdown({ base: markdownLanguage, extensions: markdownExtensions })];
const outline = (text: string) => outlineFromState(makeState(text, { extensions: ext }));

afterEach(() => {
  setActiveEditor(null);
  vi.useRealTimers();
});

describe("outlineFromState", () => {
  it("reads ATX levels 1-6 with line numbers", () => {
    const t = "# a\n## b\n### c\n#### d\n##### e\n###### f\n";
    expect(outline(t).map((h) => [h.level, h.text, h.line])).toEqual([
      [1, "a", 1], [2, "b", 2], [3, "c", 3], [4, "d", 4], [5, "e", 5], [6, "f", 6],
    ]);
  });

  it("reads setext headings", () => {
    const t = "Title\n=====\n\nSub\n---\n";
    expect(outline(t).map((h) => [h.level, h.text])).toEqual([[1, "Title"], [2, "Sub"]]);
  });

  it("strips trailing hashes", () => {
    expect(outline("## Closed ##\n").map((h) => h.text)).toEqual(["Closed"]);
  });

  it("excludes headings inside fenced code", () => {
    expect(outline("# real\n```\n# fake\n```\n").map((h) => h.text)).toEqual(["real"]);
  });

  it("excludes frontmatter comments", () => {
    expect(outline("---\n# comment\ntitle: x\n---\n# Heading\n").map((h) => h.text)).toEqual(["Heading"]);
  });

  it("strips bold, code and wikilink markup, keeping display text", () => {
    expect(outline("# **Bold** and `code` and [[note|alias]] and [[plain]]\n").map((h) => h.text)).toEqual([
      "Bold and code and alias and plain",
    ]);
  });

  it("keeps unicode text", () => {
    expect(outline("# Überblick 日本語 🎉\n").map((h) => h.text)).toEqual(["Überblick 日本語 🎉"]);
  });

  it("returns the heading start offset", () => {
    const t = "intro\n\n## Two\n";
    const h = outline(t)[0]!;
    expect(h.from).toBe(7);
    expect(t.slice(h.from)).toBe("## Two\n");
  });

  it("is empty without headings", () => {
    expect(outline("just text\n")).toEqual([]);
  });

  it("cleanHeadingText keeps snake_case and plain asterisks inside words", () => {
    expect(cleanHeadingText("snake_case_name *em* x")).toBe("snake_case_name em x");
  });
});

describe("jumpToHeading", () => {
  it("places the cursor at the heading start", () => {
    const view = makeView("a\n\n## Two\nbody\n", { extensions: ext });
    jumpToHeading(view, outlineFromState(view.state)[0]!);
    expect(view.state.selection.main.anchor).toBe(3);
    view.destroy();
  });
});

describe("active editor + tracker", () => {
  it("notifies on set/clear and ignores stale clears", () => {
    const a = makeView("a", { extensions: ext });
    const b = makeView("b", { extensions: ext });
    const seen: Array<EditorView | null> = [];
    const off = onActiveEditorChange((v) => seen.push(v));
    setActiveEditor(a);
    setActiveEditor(b);
    clearActiveEditor(a);
    expect(getActiveEditor()).toBe(b);
    clearActiveEditor(b);
    off();
    expect(seen).toEqual([a, b, null]);
    a.destroy();
    b.destroy();
  });

  it("updates 100 ms after doc changes without saving and ignores selection-only updates", () => {
    vi.useFakeTimers();
    const view = makeView("# One\n", { extensions: ext });
    setActiveEditor(view);
    const snaps: OutlineSnapshot[] = [];
    const stop = createOutlineTracker((s) => snaps.push(s));
    expect(snaps.at(-1)!.items.map((i) => i.text)).toEqual(["One"]);
    view.dispatch({ changes: { from: view.state.doc.length, insert: "## Two\n" } });
    notifyEditorUpdate(view);
    vi.advanceTimersByTime(99);
    expect(snaps.at(-1)!.items).toHaveLength(1);
    vi.advanceTimersByTime(2);
    expect(snaps.at(-1)!.items.map((i) => i.text)).toEqual(["One", "Two"]);
    const n = snaps.length;
    view.dispatch({ selection: { anchor: 1 } });
    notifyEditorUpdate(view);
    vi.advanceTimersByTime(500);
    expect(snaps.length).toBe(n);
    stop();
    view.destroy();
  });

  it("reports no editor", () => {
    const snaps: OutlineSnapshot[] = [];
    const stop = createOutlineTracker((s) => snaps.push(s));
    expect(snaps[0]).toEqual({ view: null, items: [] });
    stop();
  });
});
