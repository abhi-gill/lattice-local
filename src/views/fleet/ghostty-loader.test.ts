import { afterEach, describe, expect, it, vi } from "vitest";
import { loadGhostty } from "./ghostty-loader";

describe("loadGhostty", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("compiles and instantiates ghostty-vt.wasm without calling fetch()", async () => {
    const fetchSpy = vi.fn(() => Promise.reject(new TypeError("Load failed")));
    vi.stubGlobal("fetch", fetchSpy);

    const ghostty = await loadGhostty();
    const term = ghostty.createTerminal(80, 24);
    try {
      expect(term.cols).toBe(80);
      expect(term.rows).toBe(24);
      term.write("hello");
    } finally {
      term.free();
    }
    expect(fetchSpy).not.toHaveBeenCalled();
  });
});
