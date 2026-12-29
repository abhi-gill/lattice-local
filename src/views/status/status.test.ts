import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { afterEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import { notifyEditorUpdate, setActiveEditor } from "../../app/active-editor";
import { markdownExtensions } from "../../editor/grammar";
import { makeState, makeView } from "../../editor/testing";
import StatusBar from "./StatusBar.svelte";
import { countWords, createStatusTracker, formatStats, statsForState, type TextStats } from "./wordcount";

const ext = [markdown({ base: markdownLanguage, extensions: markdownExtensions })];
const stats = (t: string, sel?: { anchor: number; head: number }) => statsForState(makeState(t, { extensions: ext, selection: sel }));

afterEach(() => {
  setActiveEditor(null);
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("countWords", () => {
  it("counts English words", () => {
    expect(countWords("one two  three\nfour")).toBe(4);
  });
  it("treats apostrophes as part of a word", () => {
    expect(countWords("don't stop")).toBe(2);
  });
  it("ignores punctuation", () => {
    expect(countWords("Hello, world! ... --")).toBe(2);
  });
  it("counts CJK per word-like segment", () => {
    const n = countWords("我喜欢编程");
    expect(n).toBeGreaterThanOrEqual(2);
    expect(n).toBeLessThan(5 + 1);
  });
  it("does not count emoji", () => {
    expect(countWords("🎉🎉 party")).toBe(1);
  });
  it("is zero for empty text", () => {
    expect(countWords("")).toBe(0);
  });
  it("falls back to whitespace splitting without Intl.Segmenter", () => {
    vi.stubGlobal("Intl", { ...Intl, Segmenter: undefined });
    expect(countWords("  a b\tc\n")).toBe(3);
  });
});

describe("statsForState", () => {
  it("excludes frontmatter from words and characters", () => {
    const s = stats("---\ntitle: lots of words here\n---\none two three four five");
    expect(s.words).toBe(5);
    expect(s.characters).toBe("one two three four five".length);
    expect(s.selection).toBe(false);
  });
  it("counts the selection only", () => {
    const s = stats("alpha beta gamma delta", { anchor: 0, head: 10 });
    expect(s).toEqual({ words: 2, characters: 10, selection: true });
  });
  it("clips a selection that overlaps frontmatter", () => {
    const t = "---\na: b\n---\nx y z";
    const s = stats(t, { anchor: 0, head: t.length });
    expect(s.words).toBe(3);
    expect(s.selection).toBe(true);
  });
  it("is zero for an empty doc", () => {
    expect(stats("")).toEqual({ words: 0, characters: 0, selection: false });
  });
  it("formats singular and plural", () => {
    expect(formatStats({ words: 1, characters: 1, selection: false })).toBe("1 word, 1 character");
    expect(formatStats({ words: 2, characters: 9, selection: true })).toBe("2 words, 9 characters (selection)");
  });
});

describe("tracker", () => {
  it("debounces doc and selection changes by 150 ms", () => {
    vi.useFakeTimers();
    const view = makeView("one two", { extensions: ext });
    setActiveEditor(view);
    const seen: Array<TextStats | null> = [];
    const stop = createStatusTracker((s) => seen.push(s));
    expect(seen.at(-1)!.words).toBe(2);
    view.dispatch({ changes: { from: 7, insert: " three" } });
    notifyEditorUpdate(view);
    vi.advanceTimersByTime(149);
    expect(seen.at(-1)!.words).toBe(2);
    vi.advanceTimersByTime(2);
    expect(seen.at(-1)!.words).toBe(3);
    view.dispatch({ selection: { anchor: 0, head: 3 } });
    notifyEditorUpdate(view);
    vi.advanceTimersByTime(151);
    expect(seen.at(-1)).toEqual({ words: 1, characters: 3, selection: true });
    stop();
    view.destroy();
  });
  it("emits null without an active editor", () => {
    const seen: Array<TextStats | null> = [];
    const stop = createStatusTracker((s) => seen.push(s));
    expect(seen).toEqual([null]);
    stop();
  });
});

describe("StatusBar", () => {
  it("is hidden without an editor and shows live counts with one", async () => {
    vi.useFakeTimers();
    const app = mount(StatusBar, { target: document.body });
    flushSync();
    expect(document.querySelector('[data-testid="status-bar"]')).toBeNull();
    const view = makeView("hello brave world", { extensions: ext });
    setActiveEditor(view);
    flushSync();
    await tick();
    expect(document.querySelector('[data-testid="status-words"]')?.textContent).toBe("3 words");
    expect(document.querySelector('[data-testid="status-chars"]')?.textContent).toBe("17 characters");
    setActiveEditor(null);
    flushSync();
    expect(document.querySelector('[data-testid="status-bar"]')).toBeNull();
    unmount(app);
    view.destroy();
    document.body.replaceChildren();
  });
});
