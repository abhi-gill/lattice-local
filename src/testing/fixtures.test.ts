// Structural + self-consistency checks of the shared corpora (not an implementation test).
import { describe, it, expect } from "vitest";
import { parse, parseDocument } from "yaml";
import goldenJson from "../../fixtures/grammar-golden/cases.json";
import resolutionJson from "../../fixtures/grammar-golden/resolution.json";
import yamlJson from "../../fixtures/yaml-edit-corpus/cases.json";

interface Loc {
  line: number;
  col: number;
  offset: number;
}
interface Pos {
  start: Loc;
  end: Loc;
}
interface Entry {
  original?: string;
  tag?: string;
  position: Pos;
}
interface GoldenCase {
  id: string;
  input: string;
  expect: {
    links: Entry[];
    embeds: Entry[];
    tags: Entry[];
    headings: Entry[];
    blocks: Entry[];
    frontmatterPosition: Pos | null;
    frontmatter: unknown;
    frontmatterError: boolean;
  };
}

const golden = goldenJson as unknown as GoldenCase[];
const resolution = resolutionJson as unknown as {
  files: string[];
  cases: { id: string; source: string; linktext: string; expect: string | null }[];
};
const yamlCases = yamlJson as unknown as {
  id: string;
  text: string;
  invalid?: boolean;
  edits?: { op: string; key: string; expectText: string }[];
}[];

const unique = (ids: string[]) => new Set(ids).size === ids.length;

function locAt(text: string, offset: number): Loc {
  const pre = text.slice(0, offset); // JS strings index in UTF-16 units
  const nl = pre.lastIndexOf("\n");
  return { line: pre.split("\n").length - 1, col: offset - (nl + 1), offset };
}

describe("fixture corpora", () => {
  it("golden cases: unique ids, required keys, minimum size", () => {
    expect(golden.length).toBeGreaterThanOrEqual(30);
    expect(unique(golden.map((c) => c.id))).toBe(true);
    for (const c of golden) {
      expect(typeof c.input).toBe("string");
      for (const k of ["links", "embeds", "tags", "headings", "blocks", "frontmatterPosition", "frontmatter", "frontmatterError"]) {
        expect(c.expect, `${c.id}.${k}`).toHaveProperty(k);
      }
    }
  });

  it("golden positions are consistent UTF-16 spans of the input", () => {
    for (const c of golden) {
      const all: Entry[] = [...c.expect.links, ...c.expect.embeds, ...c.expect.tags, ...c.expect.headings, ...c.expect.blocks];
      if (c.expect.frontmatterPosition) all.push({ position: c.expect.frontmatterPosition });
      for (const e of all) {
        expect(e.position.start, c.id).toEqual(locAt(c.input, e.position.start.offset));
        expect(e.position.end, c.id).toEqual(locAt(c.input, e.position.end.offset));
        const span = c.input.slice(e.position.start.offset, e.position.end.offset);
        if (e.original !== undefined) expect(span, c.id).toBe(e.original);
        if (e.tag !== undefined) expect(span, c.id).toBe(e.tag);
      }
    }
  });

  it("golden corpus exercises non-BMP and multibyte offsets", () => {
    const emoji = golden.find((c) => c.id === "utf16-emoji-before-link")!;
    expect(emoji.expect.links[0].position.start.offset).toBe(3); // 2 units for the emoji + space
    expect(new TextEncoder().encode(emoji.input.slice(0, 3)).length).toBe(5); // 4 bytes + space
  });

  it("golden frontmatter expectations agree with the yaml library", () => {
    for (const c of golden) {
      const fp = c.expect.frontmatterPosition;
      if (!fp) continue;
      const block = c.input.slice(fp.start.offset, fp.end.offset).split("\n").slice(1, -1).join("\n");
      if (c.expect.frontmatterError) {
        expect(parseDocument(block).errors.length, c.id).toBeGreaterThan(0);
      } else {
        expect(parse(block) ?? {}, c.id).toEqual(c.expect.frontmatter);
      }
    }
  });

  it("resolution corpus: unique ids, expectations point at listed files", () => {
    expect(resolution.cases.length).toBeGreaterThanOrEqual(10);
    expect(unique(resolution.cases.map((c) => c.id))).toBe(true);
    for (const c of resolution.cases) {
      expect(resolution.files).toContain(c.source);
      if (c.expect !== null) expect(resolution.files, c.id).toContain(c.expect);
    }
  });

  it("yaml edit corpus: unique ids, required keys, invalid cases really are invalid", () => {
    expect(yamlCases.length).toBeGreaterThanOrEqual(10);
    expect(unique(yamlCases.map((c) => c.id))).toBe(true);
    for (const c of yamlCases) {
      if (c.invalid) {
        expect(c.edits, c.id).toBeUndefined();
      } else {
        expect(c.edits!.length, c.id).toBeGreaterThan(0);
        for (const e of c.edits!) {
          expect(["set", "add", "delete"]).toContain(e.op);
          expect(typeof e.key).toBe("string");
          expect(typeof e.expectText).toBe("string");
        }
      }
    }
    for (const id of ["duplicate-keys", "unclosed-flow"]) {
      const c = yamlCases.find((x) => x.id === id)!;
      const block = c.text.split("\n").slice(1, -2).join("\n");
      expect(parseDocument(block).errors.length, id).toBeGreaterThan(0);
    }
  });
});
