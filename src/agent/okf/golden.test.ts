// AGNT-03 parity gate: the TS engine must reproduce the frozen Node-oracle output
// (fixtures/okf-golden/expected.json) exactly, for every golden vault.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { formatJson, formatStylish } from "./format";
import { LintConfigError, lintVault } from "./lint";
import type { LintResult } from "./lint";
import { RULES_V02, isoDateDayNumber } from "./rules";
import { FIXED_NOW, readVaultDir } from "./testing/read-vault-dir";

const GOLDEN = "fixtures/okf-golden"; // vitest runs from the repo root

interface Expected {
  fixedNow: string;
  ruleIds: string[];
  vaults: Record<string, Omit<LintResult, "skippedNotUtf8">>;
}
const expected = JSON.parse(readFileSync(join(GOLDEN, "expected.json"), "utf8")) as Expected;
const tuple = (d: LintResult["diagnostics"][number]): unknown[] => [
  d.ruleId,
  d.severity,
  d.message,
  d.filePath,
  d.line,
  d.column,
];

describe("golden corpus parity", () => {
  it("uses the same fixed clock as the oracle", () => {
    expect(FIXED_NOW.toISOString()).toBe(expected.fixedNow);
  });

  for (const [name, want] of Object.entries(expected.vaults)) {
    it(`${name}: identical to the oracle`, () => {
      const got = lintVault(readVaultDir(join(GOLDEN, name)));
      // Ordered arrays on purpose: localeCompare ordering divergence must fail loudly (hazard 3).
      expect(got.diagnostics.map(tuple)).toEqual(want.diagnostics.map(tuple));
      expect(got.errorCount).toBe(want.errorCount);
      expect(got.warningCount).toBe(want.warningCount);
      expect(got.version).toEqual(want.version);
      expect(got.files).toBe(want.files);
      expect(got.excluded).toBe(want.excluded);
    });
  }

  it("covers every v0.2 rule id, and each fires in the TS output", () => {
    expect(RULES_V02.map((r) => r.id)).toEqual(expected.ruleIds);
    const fired = new Set<string>();
    for (const name of Object.keys(expected.vaults)) {
      for (const d of lintVault(readVaultDir(join(GOLDEN, name))).diagnostics) fired.add(d.ruleId);
    }
    expect(expected.ruleIds.filter((id) => !fired.has(id))).toEqual([]);
  });

  describe("hazard files", () => {
    const result = lintVault(readVaultDir(join(GOLDEN, "vault")));
    const forFile = (f: string): LintResult["diagnostics"] => result.diagnostics.filter((d) => d.filePath === f);

    it("dots-close.md and unterminated.md report the Unterminated message", () => {
      for (const f of ["dots-close.md", "unterminated.md"]) {
        expect(forFile(f).find((d) => d.ruleId === "frontmatter-parseable")?.message).toContain(
          "Unterminated frontmatter block",
        );
      }
    });

    it("CRLF and BOM files lint without frontmatter-present/parseable errors", () => {
      for (const f of ["crlf.md", "bom.md"]) {
        expect(forFile(f).filter((d) => d.ruleId === "frontmatter-present" || d.ruleId === "frontmatter-parseable")).toEqual([]);
      }
    });

    it("placeholder YAML ({{X}}) yields exactly the oracle's diagnostics for that file", () => {
      const want = (expected.vaults["vault"]?.diagnostics ?? []).filter((d) => d.filePath === "placeholder.md");
      expect(want.length).toBeGreaterThan(0);
      expect(forFile("placeholder.md").map(tuple)).toEqual(want.map(tuple));
    });

    it("dotted dirs, node_modules, dist and coverage never appear", () => {
      const bad = result.diagnostics.filter((d) =>
        d.filePath.split("/").some((s) => s.startsWith(".") || ["node_modules", "dist", "coverage"].includes(s)),
      );
      expect(bad).toEqual([]);
    });
  });

  describe("config errors", () => {
    const base = readVaultDir(join(GOLDEN, "vault-noindex"));
    it("malformed jobs.json", () => {
      let jsonMsg = "";
      try {
        JSON.parse("{ nope");
      } catch (e) {
        jsonMsg = (e as Error).message;
      }
      expect(() => lintVault({ ...base, jobsJson: "{ nope" })).toThrow(LintConfigError);
      expect(() => lintVault({ ...base, jobsJson: "{ nope" })).toThrow(
        `could not read _System/jobs.json: ${jsonMsg}`,
      );
    });
    it("non-array exclude", () => {
      expect(() => lintVault({ ...base, okfLintRc: '{"exclude": "People/"}' })).toThrow(
        '.okflintrc.json: "exclude" must be an array',
      );
    });
    it("invalid rule severity", () => {
      expect(() => lintVault({ ...base, okfLintRc: '{"rules": {"tags-type": "loud"}}' })).toThrow(
        /rule "tags-type" must be one of "off", "warning", "error"/,
      );
    });
  });

  it("isoDateDayNumber orders like Date.parse, including day overflow", () => {
    const samples: string[] = [];
    for (const y of ["0000", "1899", "2000", "2024", "2026", "2100"]) {
      for (let m = 1; m <= 12; m++) {
        for (const d of [1, 28, 29, 30, 31]) {
          samples.push(`${y}-${String(m).padStart(2, "0")}-${String(d).padStart(2, "0")}`);
        }
      }
    }
    for (let i = 1; i < samples.length; i++) {
      const a = samples[i - 1] as string;
      const b = samples[i] as string;
      expect(Math.sign(isoDateDayNumber(b) - isoDateDayNumber(a))).toBe(Math.sign(Date.parse(b) - Date.parse(a)));
    }
    for (const s of samples) expect(isoDateDayNumber(s) - isoDateDayNumber("2000-01-01")).toBe((Date.parse(s) - Date.parse("2000-01-01")) / 86400000);
  });

  it("formatters render the result", () => {
    const r = lintVault(readVaultDir(join(GOLDEN, "vault-noindex")));
    expect(formatStylish(r)).toContain("problem");
    expect(JSON.parse(formatJson(r))).toMatchObject({ errorCount: r.errorCount, warningCount: r.warningCount });
  });
});
