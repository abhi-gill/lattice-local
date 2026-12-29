import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SearchEvent, SearchOptions } from "../../ipc/types";
import { DEBOUNCE_MS, SearchModel, errorMessage, highlightSegments, lineColumn } from "./search-model";

interface Call {
  query: string;
  options: SearchOptions;
  emit: (e: SearchEvent) => void;
  id: number;
}

function fake(opts: { reject?: string } = {}) {
  const calls: Call[] = [];
  const cancelled: number[] = [];
  let next = 0;
  const model = new SearchModel({
    start: async (query, options, onEvent) => {
      if (opts.reject) throw opts.reject;
      const id = ++next;
      calls.push({ query, options, emit: onEvent, id });
      return id;
    },
    cancel: async (id) => {
      cancelled.push(id);
    },
  });
  return { model, calls, cancelled };
}

const batch = (id: number, ...paths: string[]): SearchEvent => ({
  kind: "batch",
  id,
  results: paths.map((path) => ({ path, matches: [{ line: 1, col: 0, len: 3, preview: "abc def" }] })),
});
const done = (id: number, extra: Partial<Extract<SearchEvent, { kind: "done" }>> = {}): SearchEvent => ({
  kind: "done",
  id,
  truncated: false,
  cancelled: false,
  files: 0,
  matches: 0,
  ...extra,
});

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("SearchModel", () => {
  it("debounces typing into a single search", async () => {
    const { model, calls } = fake();
    model.setQuery("z");
    model.setQuery("ze");
    model.setQuery("zebra");
    await vi.advanceTimersByTimeAsync(DEBOUNCE_MS - 1);
    expect(calls).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(1);
    expect(calls.map((c) => c.query)).toEqual(["zebra"]);
    expect(model.status).toBe("searching");
  });

  it("cancels the in-flight search before starting a new one", async () => {
    const { model, calls, cancelled } = fake();
    model.setQuery("one");
    await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
    model.setQuery("two");
    await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
    expect(calls.map((c) => c.query)).toEqual(["one", "two"]);
    expect(cancelled).toEqual([1]);
  });

  it("ignores events from a stale search id", async () => {
    const { model, calls } = fake();
    model.setQuery("one");
    await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
    model.setQuery("two");
    await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
    calls[0]!.emit(batch(1, "stale.md"));
    calls[1]!.emit(batch(2, "fresh.md"));
    expect(model.results.map((r) => r.path)).toEqual(["fresh.md"]);
  });

  it("buffers events that arrive before the start promise resolves", async () => {
    let id = 0;
    const model = new SearchModel({
      start: (_q, _o, onEvent) => {
        id = 7;
        onEvent(batch(7, "early.md"));
        return Promise.resolve(id);
      },
      cancel: async () => undefined,
    });
    model.setQuery("x");
    await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
    expect(model.results.map((r) => r.path)).toEqual(["early.md"]);
  });

  it("appends batches grouped by file in path order and reports counts", async () => {
    const { model, calls } = fake();
    model.setQuery("abc");
    await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
    calls[0]!.emit(batch(1, "b.md"));
    calls[0]!.emit(batch(1, "a.md", "c.md"));
    expect(model.results.map((r) => r.path)).toEqual(["a.md", "b.md", "c.md"]);
    calls[0]!.emit(done(1, { files: 3, matches: 3 }));
    expect(model.status).toBe("done");
    expect(model.summary()).toBe("3 results in 3 files");
  });

  it("singular summary", async () => {
    const { model, calls } = fake();
    model.setQuery("abc");
    await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
    calls[0]!.emit(batch(1, "a.md"));
    calls[0]!.emit(done(1, { files: 1, matches: 1 }));
    expect(model.summary()).toBe("1 result in 1 file");
  });

  it("shows the truncation message", async () => {
    const { model, calls } = fake();
    model.setQuery("abc");
    await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
    calls[0]!.emit(batch(1, "a.md"));
    calls[0]!.emit(done(1, { truncated: true, files: 1, matches: 1 }));
    expect(model.status).toBe("truncated");
    expect(model.summary()).toBe("Showing the first 1 results");
  });

  it("clears results and cancels when the query becomes empty", async () => {
    const { model, calls, cancelled } = fake();
    model.setQuery("abc");
    await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
    calls[0]!.emit(batch(1, "a.md"));
    model.setQuery("  ");
    expect(model.results).toEqual([]);
    expect(model.status).toBe("idle");
    expect(cancelled).toEqual([1]);
    calls[0]!.emit(batch(1, "late.md"));
    expect(model.results).toEqual([]);
  });

  it("toggles re-run the search immediately with the option", async () => {
    const { model, calls } = fake();
    model.setQuery("a.c");
    await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
    model.setRegex(true);
    model.setMatchCase(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(calls.at(-1)!.options).toMatchObject({ regex: true, matchCase: true });
    expect(calls).toHaveLength(3);
  });

  it("shows the Rust error message inline, without the prefix", async () => {
    const { model } = fake({ reject: "invalid argument: invalid regular expression" });
    model.setQuery("(");
    await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
    expect(model.status).toBe("error");
    expect(model.error).toBe("invalid regular expression");
    expect(errorMessage(new Error("boom"))).toBe("boom");
  });

  it("ignores a cancelled done event and keeps collapse state", async () => {
    const { model, calls } = fake();
    model.setQuery("abc");
    await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
    calls[0]!.emit(done(1, { cancelled: true }));
    expect(model.status).toBe("searching");
    model.toggleGroup("a.md");
    expect(model.collapsed.has("a.md")).toBe(true);
    model.toggleGroup("a.md");
    expect(model.collapsed.has("a.md")).toBe(false);
  });

  it("notifies subscribers and stops after dispose", async () => {
    const { model, calls } = fake();
    const fn = vi.fn();
    model.subscribe(fn);
    model.setQuery("abc");
    await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
    const n = fn.mock.calls.length;
    expect(n).toBeGreaterThan(0);
    model.dispose();
    calls[0]!.emit(batch(1, "a.md"));
    expect(fn.mock.calls.length).toBe(n);
  });
});

describe("highlightSegments", () => {
  it("splits around the match", () => {
    expect(highlightSegments("say zebra now", 4, 5)).toEqual([
      { text: "say ", match: false },
      { text: "zebra", match: true },
      { text: " now", match: false },
    ]);
  });

  it("uses UTF-16 offsets on multibyte text (emoji are two units)", () => {
    const preview = "\u{1F600}\u{1F600} zebra é";
    const col = preview.indexOf("zebra");
    expect(col).toBe(5);
    const segs = highlightSegments(preview, col, 5);
    expect(segs.find((s) => s.match)!.text).toBe("zebra");
    expect(segs.map((s) => s.text).join("")).toBe(preview);
  });

  it("clamps out-of-range offsets and never injects markup", () => {
    expect(highlightSegments("abc", 10, 3)).toEqual([{ text: "abc", match: false }]);
    expect(highlightSegments("<b>x</b>", 0, 3)).toEqual([
      { text: "<b>", match: true },
      { text: "x</b>", match: false },
    ]);
  });
});

describe("lineColumn", () => {
  it("maps a windowed preview column back to the full line", () => {
    const line = `${"x".repeat(300)}NEEDLE tail`;
    const preview = line.slice(250, 450);
    expect(lineColumn(line, { preview, col: 50 })).toBe(300);
  });
  it("falls back to the preview column when the line changed", () => {
    expect(lineColumn("different", { preview: "gone", col: 2 })).toBe(2);
  });
});
