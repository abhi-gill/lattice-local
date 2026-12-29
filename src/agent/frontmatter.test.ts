// @vitest-environment node
import { describe, it, expect } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { parse } from "yaml";
import { parseFrontmatter, frontmatterKeyLine } from "./frontmatter";

const dec = new TextDecoder();
const rd = (p: string): string => dec.decode(readFileSync(p));
const golden = resolve(__dirname, "../../fixtures/okf-golden");
const expected = JSON.parse(rd(resolve(golden, "expected.json"))) as unknown;

function messageFor(file: string): string {
  const found: string[] = [];
  const walk = (n: unknown): void => {
    if (Array.isArray(n)) n.forEach(walk);
    else if (n && typeof n === "object") {
      const o = n as Record<string, unknown>;
      if (o.ruleId === "frontmatter-parseable" && o.filePath === file) found.push(String(o.message));
      Object.values(o).forEach(walk);
    }
  };
  walk(expected);
  const prefix = "Frontmatter could not be parsed as YAML: ";
  return found[0].slice(prefix.length);
}

describe("parseFrontmatter (oracle port)", () => {
  it("strips BOM, handles CRLF, and computes lines", () => {
    const fm = parseFrontmatter("﻿---\r\ntype: a\r\ntitle: b\r\n---\r\nbody\r\n");
    expect(fm.present).toBe(true);
    expect(fm.data).toEqual({ type: "a", title: "b" });
    expect(fm.startLine).toBe(1);
    expect(fm.endLine).toBe(4);
    expect(fm.bodyStartLine).toBe(5);
  });

  it("only closes on exactly ---, never on ...", () => {
    const fm = parseFrontmatter("---\ntype: a\n...\nbody\n");
    expect(fm.parseError).toBe("Unterminated frontmatter block (missing closing `---`).");
    expect(fm.data).toBeNull();
    expect(parseFrontmatter("no fm").present).toBe(false);
    expect(parseFrontmatter(" ---\na: 1\n---").present).toBe(false);
  });

  it("empty block is {}; scalar/array is not a mapping", () => {
    expect(parseFrontmatter("---\n---\n").data).toEqual({});
    expect(parseFrontmatter("---\n- a\n- b\n---\n").parseError).toBe("Frontmatter must be a YAML mapping.");
    expect(parseFrontmatter("---\njust text\n---\n").parseError).toBe("Frontmatter must be a YAML mapping.");
  });

  it("yaml errors carry the library message (golden + placeholder)", () => {
    const bad = rd(resolve(golden, "vault/bad-yaml.md"));
    expect(parseFrontmatter(bad).parseError).toBe(messageFor("bad-yaml.md"));
    const alias = rd(resolve(golden, "vault/alias-undefined.md"));
    expect(parseFrontmatter(alias).parseError).toBe(messageFor("alias-undefined.md"));
    const src = "---\nby: {{AGENT_SLUG}}/opus\n---\n";
    let want = "";
    try {
      parse("by: {{AGENT_SLUG}}/opus");
    } catch (e) {
      want = (e as Error).message;
    }
    expect(want).not.toBe("");
    expect(parseFrontmatter(src).parseError).toBe(want);
  });

  it("frontmatterKeyLine finds the key line or falls back", () => {
    const fm = parseFrontmatter("---\ntype: a\n  title : b\n---\n");
    expect(frontmatterKeyLine(fm, "type")).toBe(2);
    expect(frontmatterKeyLine(fm, "title")).toBe(3);
    expect(frontmatterKeyLine(fm, "nope")).toBe(1);
    expect(frontmatterKeyLine(parseFrontmatter("x"), "k")).toBe(1);
  });
});
