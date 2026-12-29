// @vitest-environment node
import { describe, it, expect } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { openBuffer, serialize, isDirty, docTextFromDisk } from "./buffer";
import { noteFromBytes } from "../testing/note-from-bytes";

const DIR = join(__dirname, "../../fixtures/synthetic-vault");
const bytes = (n: string) => new Uint8Array(readFileSync(join(DIR, n)));
const open = (n: string) => openBuffer(n, noteFromBytes(bytes(n)));
const dec = (b: Uint8Array) => new TextDecoder("utf-8", { ignoreBOM: true }).decode(b);
const orig = (n: string) => dec(bytes(n));

const TEXT_FIXTURES = [
  "bom.md", "crlf.md", "cr-only.md", "mixed-eol.md", "lf-no-final-newline.md",
  "only-frontmatter.md", "empty.md", "yaml-quirks.md", "trailing-spaces-tabs.md", "wikilinks.md",
  "canvas-tab-indented.canvas", "canvas-minified.canvas", "canvas-pretty-lf.canvas", "config.base",
];

describe("byte stability", () => {
  for (const f of TEXT_FIXTURES) {
    it(`serialize(open(${f})) reproduces original bytes`, () => {
      const { state, meta } = open(f);
      const out = serialize(state, meta);
      expect(Array.from(new TextEncoder().encode(out))).toEqual(Array.from(bytes(f)));
      expect(isDirty(state, meta)).toBe(false);
    });
  }

  it("invalid-utf8.md is refused before this layer", () => {
    expect(() => noteFromBytes(bytes("invalid-utf8.md"))).toThrow("not valid UTF-8");
  });
});

describe("BOM", () => {
  it("is stripped from the doc, kept in meta, restored exactly once", () => {
    const { state, meta } = open("bom.md");
    expect(state.doc.sliceString(0, 1)).not.toBe("﻿");
    expect(meta.bom).toBe(true);
    const out = serialize(state, meta);
    expect(out.startsWith("﻿")).toBe(true);
    expect(out.startsWith("﻿﻿")).toBe(false);
  });
  it("docTextFromDisk strips only a real BOM", () => {
    expect(docTextFromDisk("﻿a", { bom: true })).toBe("a");
    expect(docTextFromDisk("a", { bom: false })).toBe("a");
  });
});

describe("CRLF", () => {
  it("uses CRLF line break and round-trips; toString() would be wrong (negative control)", () => {
    const { state, meta } = open("crlf.md");
    const text = orig("crlf.md");
    expect(state.lineBreak).toBe("\r\n");
    expect(state.doc.lines).toBe(text.split("\r\n").length);
    expect(serialize(state, meta)).toBe(text);
    // Regression guard: Text.toString always joins with LF.
    expect(state.doc.toString()).not.toBe(text);
    expect(state.doc.toString()).toBe(text.replace(/\r\n/g, "\n"));
  });
});

describe("read-only", () => {
  it("cr-only", () => {
    const { state, meta } = open("cr-only.md");
    expect(meta.readOnly).toBe(true);
    expect(meta.readOnlyReason).toBe("cr line endings");
    expect(state.readOnly).toBe(true);
  });
  it("mixed", () => {
    const { state, meta } = open("mixed-eol.md");
    expect(meta.readOnly).toBe(true);
    expect(meta.readOnlyReason).toBe("mixed line endings");
    expect(state.readOnly).toBe(true);
  });
});

describe("small edit", () => {
  for (const f of ["lf-no-final-newline.md", "crlf.md", "bom.md", "yaml-quirks.md"]) {
    it(`only the inserted range changes in ${f}`, () => {
      const { state, meta } = open(f);
      const next = state.update({ changes: { from: 3, insert: "X" } }).state;
      const before = serialize(state, meta);
      const after = serialize(next, meta);
      const off = meta.bom ? 1 : 0;
      expect(after).toBe(before.slice(0, 3 + off) + "X" + before.slice(3 + off));
      expect(isDirty(next, meta)).toBe(true);
    });
  }
});
