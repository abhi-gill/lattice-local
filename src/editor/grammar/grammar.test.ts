import { markdownLanguage } from "@codemirror/lang-markdown";
import type { MarkdownParser } from "@lezer/markdown";
import { describe, expect, it } from "vitest";
import { markdownExtensions } from "./index";

const parser = (markdownLanguage.parser as MarkdownParser).configure(markdownExtensions);

interface N {
  name: string;
  from: number;
  to: number;
}

function nodes(text: string, names?: string[]): N[] {
  const out: N[] = [];
  parser.parse(text).iterate({
    enter(n) {
      if (!names || names.includes(n.name)) out.push({ name: n.name, from: n.from, to: n.to });
    },
  });
  return out;
}

function names(text: string): string[] {
  return nodes(text).map((n) => n.name);
}

const WL = ["Wikilink", "WikilinkMark", "WikilinkTarget", "WikilinkSeparator", "WikilinkAlias", "Embed"];

describe("Wikilink / Embed", () => {
  it("[[a]] yields Wikilink with marks and target", () => {
    expect(nodes("[[a]]", WL)).toEqual([
      { name: "Wikilink", from: 0, to: 5 },
      { name: "WikilinkMark", from: 0, to: 2 },
      { name: "WikilinkTarget", from: 2, to: 3 },
      { name: "WikilinkMark", from: 3, to: 5 },
    ]);
  });

  it("[[a|b]] adds separator and alias", () => {
    expect(nodes("[[a|b]]", WL).map((n) => [n.name, n.from, n.to])).toEqual([
      ["Wikilink", 0, 7],
      ["WikilinkMark", 0, 2],
      ["WikilinkTarget", 2, 3],
      ["WikilinkSeparator", 3, 4],
      ["WikilinkAlias", 4, 5],
      ["WikilinkMark", 5, 7],
    ]);
  });

  it("table-escaped separator keeps the backslash out of the target", () => {
    const t = nodes("[[a\\|b]]", WL);
    expect(t.find((n) => n.name === "WikilinkTarget")).toEqual({ name: "WikilinkTarget", from: 2, to: 3 });
    expect(t.find((n) => n.name === "WikilinkSeparator")).toEqual({ name: "WikilinkSeparator", from: 3, to: 5 });
  });

  it("heading and block subpaths stay inside the target", () => {
    expect(nodes("[[a#H]]", ["WikilinkTarget"])).toEqual([{ name: "WikilinkTarget", from: 2, to: 5 }]);
    expect(nodes("[[a#^id]]", ["WikilinkTarget"])).toEqual([{ name: "WikilinkTarget", from: 2, to: 7 }]);
    expect(nodes("[[#H]]", ["WikilinkTarget"])).toEqual([{ name: "WikilinkTarget", from: 2, to: 4 }]);
  });

  it("![[a]] is an Embed with the same children", () => {
    expect(nodes("![[a]]", WL).map((n) => [n.name, n.from, n.to])).toEqual([
      ["Embed", 0, 6],
      ["WikilinkMark", 0, 3],
      ["WikilinkTarget", 3, 4],
      ["WikilinkMark", 4, 6],
    ]);
    expect(names("![[a]]")).not.toContain("Image");
  });

  it("unterminated, line-spanning and empty forms are not wikilinks", () => {
    expect(nodes("[[a", ["Wikilink"])).toEqual([]);
    expect(nodes("[[a\nb]]", ["Wikilink"])).toEqual([]);
    expect(nodes("[[]]", ["Wikilink"])).toEqual([]);
    expect(nodes("[[|x]]", ["Wikilink"])).toEqual([]);
    expect(nodes("[[a]", ["Wikilink"])).toEqual([]);
  });

  it("a later valid link on the same line still parses after a failed one", () => {
    expect(nodes("[[a [[b]]", ["Wikilink"])).toEqual([{ name: "Wikilink", from: 4, to: 9 }]);
  });

  it("inline code, fenced code and escapes yield none", () => {
    expect(nodes("`[[a]]`", ["Wikilink"])).toEqual([]);
    expect(nodes("```\n[[a]]\n```\n", ["Wikilink"])).toEqual([]);
    expect(nodes("\\[\\[a\\]\\]", ["Wikilink"])).toEqual([]);
  });

  it("falls through to default Link parsing for markdown links", () => {
    expect(names("[t](x.md)")).toContain("Link");
  });
});

describe("Tag", () => {
  it("parses simple, nested and underscore/dash tags", () => {
    expect(nodes("#tag", ["Tag"])).toEqual([{ name: "Tag", from: 0, to: 4 }]);
    expect(nodes("x #a/b", ["Tag"])).toEqual([{ name: "Tag", from: 2, to: 6 }]);
    expect(nodes("#a_b-c.", ["Tag"])).toEqual([{ name: "Tag", from: 0, to: 6 }]);
  });

  it("rejects numeric-only, word-attached and heading hashes", () => {
    expect(nodes("#123", ["Tag"])).toEqual([]);
    expect(nodes("word#x", ["Tag"])).toEqual([]);
    expect(nodes("a#b", ["Tag"])).toEqual([]);
    expect(nodes("# Title", ["Tag"])).toEqual([]);
    expect(nodes("a/#c ##d &#e", ["Tag"])).toEqual([]);
  });

  it("does not tag URL fragments or link destinations", () => {
    expect(nodes("https://x.y/p#q", ["Tag"])).toEqual([]);
    expect(nodes("[t](#sec)", ["Tag"])).toEqual([]);
    expect(nodes("[[#Heading]]", ["Tag"])).toEqual([]);
  });

  it("accepts a tag inside a heading and after punctuation", () => {
    expect(nodes("# Title #real", ["Tag"])).toEqual([{ name: "Tag", from: 8, to: 13 }]);
    expect(nodes("(#paren)", ["Tag"])).toEqual([{ name: "Tag", from: 1, to: 7 }]);
  });
});

describe("Highlight", () => {
  it("==text== yields marks around the content", () => {
    expect(nodes("==hi==", ["Highlight", "HighlightMark"]).map((n) => [n.name, n.from, n.to])).toEqual([
      ["Highlight", 0, 6],
      ["HighlightMark", 0, 2],
      ["HighlightMark", 4, 6],
    ]);
  });

  it("is not produced for spaced or triple delimiters", () => {
    expect(nodes("== x ==", ["Highlight"])).toEqual([]);
    expect(nodes("===", ["Highlight"])).toEqual([]);
  });
});

describe("pathological input (T-01-34)", () => {
  it("parses long single lines quickly", () => {
    for (const unit of ["[[", "#a", "==", "![["]) {
      const text = unit.repeat(100_000);
      const t0 = performance.now();
      parser.parse(text);
      expect(performance.now() - t0).toBeLessThan(500);
    }
    const text = "x".repeat(200_000);
    const t0 = performance.now();
    parser.parse(`[[${text}`);
    expect(performance.now() - t0).toBeLessThan(500);
  });
});

describe("Frontmatter", () => {
  const FM = ["Frontmatter", "FrontmatterMark", "FrontmatterContent"];

  it("yields Frontmatter[Mark, Content, Mark] covering both fences", () => {
    const text = "---\na: 1\n---\nbody\n";
    expect(nodes(text, FM).map((n) => [n.name, n.from, n.to])).toEqual([
      ["Frontmatter", 0, 12],
      ["FrontmatterMark", 0, 3],
      ["FrontmatterContent", 4, 8],
      ["FrontmatterMark", 9, 12],
    ]);
  });

  it("accepts ... as the closing fence", () => {
    expect(nodes("---\na: 1\n...\nx", ["Frontmatter"])).toEqual([{ name: "Frontmatter", from: 0, to: 12 }]);
  });

  it("an empty block has no content node", () => {
    const n = nodes("---\n---\nbody\n", FM).map((x) => x.name);
    expect(n).toEqual(["Frontmatter", "FrontmatterMark", "FrontmatterMark"]);
  });

  it("is not recognised off line 1, unclosed, or with a trailing suffix", () => {
    expect(nodes("\n---\na: 1\n---\n", ["Frontmatter"])).toEqual([]);
    expect(nodes("text\n---\na: 1\n---\n", ["Frontmatter"])).toEqual([]);
    expect(nodes("---\na: 1\nno close\n", ["Frontmatter"])).toEqual([]);
    expect(nodes("--- x\na: 1\n---\n", ["Frontmatter"])).toEqual([]);
  });

  it("does not parse the content as Markdown", () => {
    const n = names("---\ntitle: \"[[x]] #nope\"\n# not heading\n---\n[[y]]\n");
    expect(n.filter((x) => x === "Wikilink")).toHaveLength(1);
    expect(n).not.toContain("Tag");
    expect(n).not.toContain("ATXHeading1");
  });

  it("works with CRLF documents and a frontmatter-only document", () => {
    const crlf = nodes("---\r\na: 1\r\n---\r\nbody\r\n", FM).map((n) => [n.name, n.from, n.to]);
    expect(crlf).toEqual([
      ["Frontmatter", 0, 14],
      ["FrontmatterMark", 0, 3],
      ["FrontmatterContent", 5, 9],
      ["FrontmatterMark", 11, 14],
    ]);
    expect(nodes("---\na: 1\n---", ["Frontmatter"])).toEqual([{ name: "Frontmatter", from: 0, to: 12 }]);
  });
});
