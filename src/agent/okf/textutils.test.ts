import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { parseFrontmatter } from "../frontmatter";
import { compileExclusion, parseLintConfig, selectBundle } from "./scope";
import {
  bodyOf,
  dirnameOf,
  extractLinks,
  FOOTNOTE_USE_RE,
  footnoteUses,
  isInternalLink,
  LINK_RE,
  maskCode,
  resolveBundlePath,
  stripLinkSuffix,
} from "./textutils";

const VAULT = "fixtures/okf-golden/vault";
const expected = JSON.parse(readFileSync("fixtures/okf-golden/expected.json", "utf8")) as {
  vaults: Record<string, { diagnostics: Array<{ ruleId: string; message: string; filePath: string; line: number; column: number }> }>;
};

function walkAll(root: string, dir = ""): string[] {
  const out: string[] = [];
  for (const e of readdirSync(join(root, dir), { withFileTypes: true })) {
    const rel = dir ? `${dir}/${e.name}` : e.name;
    if (e.isDirectory()) out.push(...walkAll(root, rel));
    else if (e.isFile()) out.push(rel);
  }
  return out;
}

describe("extractLinks", () => {
  it("reproduces the oracle's valid-links line/column on the golden vault", () => {
    const rd = (p: string): string | null => {
      try {
        return readFileSync(`${VAULT}/${p}`, "utf8");
      } catch {
        return null;
      }
    };
    const scope = parseLintConfig(rd("_System/jobs.json"), rd(".okflintrc.json"));
    const { files } = selectBundle(walkAll(VAULT), scope.excluded);
    const fileSet = new Set(files.map((f) => f.relPath));
    const got: string[] = [];
    for (const f of files) {
      const content = readFileSync(`${VAULT}/${f.relPath}`, "utf8");
      const fm = parseFrontmatter(content);
      for (const link of extractLinks(bodyOf(content, fm.bodyStartLine), fm.bodyStartLine)) {
        if (!isInternalLink(link.target)) continue;
        const stripped = stripLinkSuffix(link.target);
        if (!stripped || !stripped.toLowerCase().endsWith(".md")) continue;
        const key = resolveBundlePath(stripped.startsWith("/") ? "" : dirnameOf(f.relPath), stripped);
        if (!fileSet.has(key)) {
          got.push(`${f.relPath}:${link.line}:${link.column}:Cross-link \`${link.target}\` does not resolve to a file in the bundle.`);
        }
      }
    }
    const want = expected.vaults["vault"]!.diagnostics
      .filter((d) => d.ruleId === "valid-links")
      .map((d) => `${d.filePath}:${d.line}:${d.column}:${d.message}`);
    expect(got.sort()).toEqual(want.sort());
    expect(want.length).toBeGreaterThan(5);
  });

  it("ignores links inside fences and inline code, keeping others on the same line", () => {
    const src = ["intro [a](a.md)", "```", "[fenced](f.md)", "```", "`[inline](i.md)` and [b](b.md)", "    [indented](x.md)", "~~~", "[tilde](t.md)", "~~~", "[c](c.md \"title\")"].join("\n");
    expect(extractLinks(src).map((l) => [l.target, l.line, l.column])).toEqual([
      ["a.md", 1, 7],
      ["b.md", 5, 22],
      ["c.md", 10, 1],
    ]);
    // Oracle quirk kept verbatim: the opener is stored as its first 3 characters, so a 3-backtick line
    // closes a 4-backtick fence and the link after it is extracted.
    expect(extractLinks("````\n[x](x.md)\n```\n[y](y.md)\n````\n[z](z.md)").map((l) => l.target)).toEqual(["y.md"]);
    // ~~~ does not close a ``` fence
    expect(extractLinks("```\n~~~\n[x](x.md)\n```\n[y](y.md)").map((l) => l.target)).toEqual(["y.md"]);
  });

  it("offsets line numbers by startLine and handles CRLF", () => {
    expect(extractLinks("a\r\n[x](x.md)", 10)).toEqual([{ target: "x.md", line: 11, column: 1 }]);
  });

  it("resets lastIndex so a dirty shared regex cannot skip matches (hazard 7)", () => {
    LINK_RE.lastIndex = 50;
    FOOTNOTE_USE_RE.lastIndex = 50;
    expect(extractLinks("[x](x.md)")).toHaveLength(1);
    FOOTNOTE_USE_RE.lastIndex = 50;
    expect(footnoteUses("see [^a] and [^b]")).toEqual(["a", "b"]);
    const first = extractLinks("[a](a.md) [b](b.md)");
    const second = extractLinks("[c](c.md)");
    expect(first.map((l) => l.target)).toEqual(["a.md", "b.md"]);
    expect(second.map((l) => l.target)).toEqual(["c.md"]);
    expect(LINK_RE.lastIndex).toBe(0);
  });
});

describe("link target helpers", () => {
  it("classifies internal links and strips suffixes", () => {
    expect(isInternalLink("a.md")).toBe(true);
    expect(isInternalLink("/a.md")).toBe(true);
    expect(isInternalLink("#frag")).toBe(false);
    expect(isInternalLink("https://x.y")).toBe(false);
    expect(isInternalLink("mailto:a@b")).toBe(false);
    expect(stripLinkSuffix("a.md#h")).toBe("a.md");
    expect(stripLinkSuffix("a.md?x=1#h")).toBe("a.md");
  });

  it("footnoteUses skips definitions, code and duplicates", () => {
    const masked = maskCode("x [^a] [^a] [^b]\n[^c]: def\n`[^d]`\n```\n[^e]\n```\n[x][^f]");
    expect(footnoteUses(masked)).toEqual(["a", "b"]);
  });
});

describe("resolveBundlePath (POSIX, non-clamping)", () => {
  it("resolves relative, dot and rooted targets", () => {
    expect(resolveBundlePath("", "a.md")).toBe("a.md");
    expect(resolveBundlePath("nested", "../a.md")).toBe("a.md");
    expect(resolveBundlePath("a/b", "./c/../d.md")).toBe("a/b/d.md");
    expect(resolveBundlePath("a/b", "/x/y.md")).toBe("x/y.md");
    expect(resolveBundlePath("a/b", "//x.md")).toBe("x.md");
  });

  it("does not clamp at the root: escapes stay outside the bundle key space", () => {
    expect(resolveBundlePath("", "../x.md")).toBe("../x.md");
    expect(resolveBundlePath("", "../../x.md")).toBe("../../x.md");
    expect(resolveBundlePath("a", "../../x.md")).toBe("../x.md");
    expect(resolveBundlePath("a", "../../x.md")).not.toBe("x.md"); // a clamping resolver would hit x.md
    expect(resolveBundlePath("", "/../x.md")).toBe("../x.md");
    const set = new Set(["x.md"]);
    expect(set.has(resolveBundlePath("", "../x.md"))).toBe(false);
    expect(set.has(resolveBundlePath("a", "../../x.md"))).toBe(false);
  });

  it("dirnameOf", () => {
    expect(dirnameOf("a.md")).toBe("");
    expect(dirnameOf("a/b/c.md")).toBe("a/b");
  });
});

it("textutils has no node: imports", () => {
  expect(readFileSync("src/agent/okf/textutils.ts", "utf8")).not.toMatch(/from\s+["']node:/);
  expect(compileExclusion).toBeTypeOf("function");
});
