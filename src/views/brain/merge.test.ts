import { describe, expect, it } from "vitest";
import type { BrainItem } from "../../ipc/brain-types";
import { fnv1a, mergeResults, normalizeUri } from "./merge";

const item = (brainId: string, id: string, rank: number, over: Partial<BrainItem> = {}): BrainItem => ({
  brainId,
  brainName: brainId.toUpperCase(),
  id,
  title: `title ${brainId} ${id}`,
  snippet: `snippet ${brainId} ${id}`,
  uri: null,
  score: null,
  rank,
  kind: "search",
  stale: false,
  degraded: false,
  ...over,
});

describe("mergeResults", () => {
  it("single_brain_keeps_order", () => {
    const rows = mergeResults(new Map([["a", [item("a", "1", 1), item("a", "2", 2), item("a", "3", 3)]]]));
    expect(rows.map((r) => r.primary.id)).toEqual(["1", "2", "3"]);
  });

  it("rrf_order_matches_hand_computation", () => {
    // a: a1(1) a2(2) ; b: b1(1) b2(2). Scores: a1=b1=1/61, a2=b2=1/62. Ties break by brain name.
    const rows = mergeResults(new Map([["a", [item("a", "1", 1), item("a", "2", 2)]], ["b", [item("b", "1", 1), item("b", "2", 2)]]]));
    expect(rows.map((r) => `${r.primary.brainId}${r.primary.id}`)).toEqual(["a1", "b1", "a2", "b2"]);
    expect(rows[0].score).toBeCloseTo(1 / 61, 12);
    expect(rows[2].score).toBeCloseTo(1 / 62, 12);
  });

  it("uri_equal_collapses_with_both_origins", () => {
    const a = item("a", "1", 3, { uri: "HTTPS://Example.COM/Page/#frag" });
    const b = item("b", "9", 1, { uri: "https://example.com/Page", title: "other", snippet: "other" });
    const rows = mergeResults(new Map([["a", [a]], ["b", [b]]]));
    expect(rows).toHaveLength(1);
    expect(rows[0].origins.map((o) => o.brainId).sort()).toEqual(["a", "b"]);
    expect(rows[0].primary.brainId).toBe("b");
    expect(rows[0].score).toBeCloseTo(1 / 63 + 1 / 61, 12);
  });

  it("different_snippets_not_merged", () => {
    const rows = mergeResults(new Map([["a", [item("a", "1", 1, { title: "Same", snippet: "one" })]], ["b", [item("b", "1", 1, { title: "Same", snippet: "two" })]]]));
    expect(rows).toHaveLength(2);
  });

  it("same_title_and_snippet_collapses", () => {
    const rows = mergeResults(new Map([["a", [item("a", "1", 1, { title: " Same  Title ", snippet: "Body\ttext" })]], ["b", [item("b", "2", 2, { title: "same title", snippet: "body text" })]]]));
    expect(rows).toHaveLength(1);
    expect(rows[0].origins).toHaveLength(2);
  });

  it("every_row_has_attribution", () => {
    const rows = mergeResults(new Map([["a", [item("a", "1", 1)]], ["b", [item("b", "1", 1, { uri: "x://y" })]]]));
    for (const r of rows) {
      expect(r.origins.length).toBeGreaterThan(0);
      expect(r.origins.every((o) => o.brainName !== "")).toBe(true);
    }
  });

  it("order_independent_of_map_insertion", () => {
    const a = [item("a", "1", 1, { uri: "u://x" }), item("a", "2", 2)];
    const b = [item("b", "1", 1), item("b", "2", 2, { uri: "u://x/" })];
    const one = mergeResults(new Map([["a", a], ["b", b]]));
    const two = mergeResults(new Map([["b", b], ["a", a]]));
    expect(two).toEqual(one);
  });

  it("stale_and_degraded_propagate_from_any_origin", () => {
    const rows = mergeResults(new Map([["a", [item("a", "1", 1, { uri: "u://x", stale: true })]], ["b", [item("b", "1", 1, { uri: "u://x", degraded: true })]]]));
    expect(rows).toHaveLength(1);
    expect(rows[0].stale).toBe(true);
    expect(rows[0].degraded).toBe(true);
  });

  it("total_on_empty_and_duplicate_ids", () => {
    expect(mergeResults(new Map())).toEqual([]);
    expect(mergeResults(new Map([["a", []]]))).toEqual([]);
    const rows = mergeResults(new Map([["a", [item("a", "1", 1), item("a", "1", 2, { title: "t2", snippet: "s2" })]]]));
    expect(rows).toHaveLength(2);
    expect(new Set(rows.map((r) => r.key)).size).toBe(2);
  });

  it("no_uri_empty_text_never_merged", () => {
    const rows = mergeResults(new Map([["a", [item("a", "1", 1, { title: "", snippet: "" })]], ["b", [item("b", "1", 1, { title: "", snippet: "" })]]]));
    expect(rows).toHaveLength(2);
  });

  it("normalizers", () => {
    expect(normalizeUri("HTTP://A.B/x/#f")).toBe("http://a.b/x");
    expect(normalizeUri("")).toBeNull();
    expect(normalizeUri(null)).toBeNull();
    expect(fnv1a("a")).toBe("e40c292c");
  });
});
