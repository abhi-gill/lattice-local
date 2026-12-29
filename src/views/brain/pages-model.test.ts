import { describe, expect, it } from "vitest";
import { appendPage, canListPages, formatSchema, readErrorMessage, sanitizeForDisplay, shortBody, skillSummary, sourceLabel } from "./pages-model";
import type { CapabilityProfile } from "../../ipc/brain-types";

describe("pages-model", () => {
  it("appendPage de-duplicates by id and keeps order", () => {
    const a = appendPage([], { items: [{ id: "1", title: "a", uri: null }, { id: "2", title: "b", uri: null }], nextCursor: "c", stale: false });
    const b = appendPage(a, { items: [{ id: "2", title: "b2", uri: null }, { id: "3", title: "c", uri: null }], nextCursor: null, stale: false });
    expect(b.map((p) => p.id)).toEqual(["1", "2", "3"]);
    expect(b[1]!.title).toBe("b");
    expect(a).toHaveLength(2);
  });

  it("sanitizeForDisplay strips control and bidi characters but keeps newlines and tabs", () => {
    expect(sanitizeForDisplay("a\u0000b‮c​d\te\nf\u0007")).toBe("abcd\te\nf");
    expect(sanitizeForDisplay(null)).toBe("");
  });

  it("shortBody cuts by code point with an ellipsis", () => {
    expect(shortBody("abcdef", 3)).toBe("abc…");
    expect(shortBody("abc", 3)).toBe("abc");
    expect([...shortBody("\u{1F600}\u{1F600}\u{1F600}", 2)]).toHaveLength(3);
  });

  it("skillSummary uses the first description line", () => {
    expect(skillSummary({ name: "Plan", description: "First line\nSecond" })).toEqual({ name: "Plan", blurb: "First line" });
    expect(skillSummary({ name: "", description: null }).name).toBe("(unnamed skill)");
  });

  it("readErrorMessage maps codes to fixed sentences and never echoes the raw text", () => {
    expect(readErrorMessage("[brain/offline] <img onerror=x>", "pages")).toBe("This brain is offline and has nothing cached for this request.");
    expect(readErrorMessage("[brain/auth_required] x", "pages")).toContain("needs sign-in");
    expect(readErrorMessage("[brain/invalid] secret-token", "page")).toBe("This brain rejected the request.");
    expect(readErrorMessage("weird secret-token", "skills")).toBe("Could not load skills.");
  });

  it("sourceLabel and formatSchema", () => {
    expect(sourceLabel("override")).toBe("You chose");
    expect(sourceLabel("none")).toBe("Not exposed");
    expect(formatSchema({ type: "object" })).toContain('"type": "object"');
    const cyc: Record<string, unknown> = {};
    cyc.self = cyc;
    expect(formatSchema(cyc)).toBe("(schema could not be shown)");
  });

  it("canListPages needs a resolved listPages slot", () => {
    const p = (source: "none" | "suggested"): CapabilityProfile => ({
      brainId: "b",
      tools: [],
      resources: [],
      prompts: [],
      slots: [{ slot: "listPages", tool: "x", source, confirmed: false }],
    });
    expect(canListPages(p("suggested"))).toBe(true);
    expect(canListPages(p("none"))).toBe(false);
    expect(canListPages(null)).toBe(false);
  });
});
