import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { isIsoDate, isIso8601DateTime } from "./datetime";

interface Case {
  value: string;
  valid: boolean;
}
const table = JSON.parse(readFileSync("fixtures/okf-golden/datetime-cases.json", "utf8")) as {
  nodeMajor: number;
  cases: Case[];
};

// Verbatim oracle implementation, used only as a live V8 reference inside this test process.
const ORACLE_RE = /^\d{4}-\d{2}-\d{2}(?:[T ]\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:?\d{2})?)?$/;
const oracle = (v: string): boolean => ORACLE_RE.test(v) && !Number.isNaN(Date.parse(v));
const p2 = (n: number): string => String(n).padStart(2, "0");
const v8 = process.versions.v8 !== undefined;

describe("isIso8601DateTime", () => {
  it("matches every frozen Node 22 verdict", () => {
    expect(table.cases.length).toBeGreaterThanOrEqual(60);
    for (const c of table.cases) {
      expect(isIso8601DateTime(c.value), JSON.stringify(c.value)).toBe(c.valid);
    }
  });

  it.runIf(v8)("matches live Date.parse (V8) on the table and on field sweeps", () => {
    for (const c of table.cases) expect(isIso8601DateTime(c.value), JSON.stringify(c.value)).toBe(oracle(c.value));
    for (const sep of ["T", " "]) {
      const sweeps: Array<(i: number) => string> = [
        (i) => `2026-${p2(i)}-01${sep}00:00:00Z`,
        (i) => `2026-01-${p2(i)}${sep}00:00:00Z`,
        (i) => `2026-${p2(i)}-${p2(i)}`,
        (i) => `2026-01-01${sep}${p2(i)}:00:00Z`,
        (i) => `2026-01-01${sep}${p2(i)}:00`,
        (i) => `2026-01-01${sep}00:${p2(i)}:00Z`,
        (i) => `2026-01-01${sep}00:00:${p2(i)}Z`,
        (i) => `2026-01-01${sep}24:${p2(i)}:00`,
        (i) => `2026-01-01${sep}24:00:${p2(i)}`,
        (i) => `2026-01-01${sep}00:00:00.${p2(i)}`,
        (i) => `2026-01-01${sep}24:00:00.${p2(i)}`,
      ];
      for (const f of sweeps) for (let i = 0; i < 100; i++) expect(isIso8601DateTime(f(i)), f(i)).toBe(oracle(f(i)));
      // Offsets: every hh x mm pair, colon and compact spellings, both signs.
      for (const sign of ["+", "-"]) {
        for (let h = 0; h < 100; h++) {
          for (let mm = 0; mm < 100; mm++) {
            for (const zone of [`${sign}${p2(h)}:${p2(mm)}`, `${sign}${p2(h)}${p2(mm)}`]) {
              const v = `2026-01-01${sep}00:00:00${zone}`;
              if (isIso8601DateTime(v) !== oracle(v)) expect(isIso8601DateTime(v), v).toBe(oracle(v));
            }
          }
        }
      }
    }
    // Year / fraction / hour-24 shapes.
    for (const v of ["0000-01-01", "0000-00-01", "9999-12-31T23:59:59Z", "2026-02-30T24:00:00", "2026-01-01T24:00:00.000000",
      "2026-01-01T24:00:00.1", "2026-01-01T00:00:00.123456789012Z", "2026-01-01T24:00Z", "2026-01-01 24:00:00+05:30"]) {
      expect(isIso8601DateTime(v), v).toBe(oracle(v));
    }
  });

  it("applies the measured V8 range rules", () => {
    const t = isIso8601DateTime;
    expect(t("2026-02-30")).toBe(true); // no calendar check
    expect(t("2026-13-01")).toBe(false);
    expect(t("2026-01-32")).toBe(false);
    expect(t("2026-01-01T24:00:00")).toBe(true);
    expect(t("2026-01-01T24:00:00.000Z")).toBe(true);
    expect(t("2026-01-01T24:00:00.5")).toBe(false);
    expect(t("2026-01-01T24:01:00")).toBe(false);
    expect(t("2026-01-01T00:60:00")).toBe(false);
    expect(t("2026-01-01T00:00:60")).toBe(false);
    expect(t("2026-01-01T00:00:00+24:00")).toBe(false);
    expect(t("2026-01-01T00:00:00+25:00")).toBe(false);
    expect(t("2026-01-01T00:00:00+05:60")).toBe(false);
    expect(t("2026-01-01T00:00:00+0530")).toBe(true);
    expect(t("2026-01-01T00:00:00-0100")).toBe(true);
    expect(t("2026-01-01 00:00:00")).toBe(true);
    expect(t("2026-01-01T00:00:00.123456789Z")).toBe(true);
    expect(t("2026-01-01t00:00:00Z")).toBe(false);
    expect(t("2026-01-01T00:00:00z")).toBe(false);
    // Documented V8 quirk: the space-separated form goes through the legacy parser and accepts a
    // wider offset than the T form.
    expect(t("2026-01-01 00:00:00+24:00")).toBe(true);
    expect(t("2026-01-01T00:00:00+24:00")).toBe(false);
  });
});

describe("isIsoDate", () => {
  it("accepts the date-only shape with month 1-12 and day 1-31", () => {
    expect(isIsoDate("2026-10-05")).toBe(true);
    expect(isIsoDate("2026-02-30")).toBe(true);
    expect(isIsoDate("2026-13-01")).toBe(false);
    expect(isIsoDate("2026-01-00")).toBe(false);
    expect(isIsoDate("2026-01-01T00:00")).toBe(false);
    expect(isIsoDate(" 2026-01-01")).toBe(false);
    if (v8) {
      for (let m = 0; m < 100; m++) {
        for (const d of [0, 1, 28, 30, 31, 32, 99]) {
          const v = `2026-${p2(m)}-${p2(d)}`;
          expect(isIsoDate(v), v).toBe(/^\d{4}-\d{2}-\d{2}$/.test(v) && !Number.isNaN(Date.parse(v)));
        }
      }
    }
  });
});

describe("static guard", () => {
  it("source never uses the engine date parser", () => {
    const src = readFileSync("src/agent/okf/datetime.ts", "utf8")
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/^\s*\/\/.*$/gm, "")
      .replace(/\/\/.*$/gm, "");
    expect(src).not.toMatch(/Date\.parse/);
    expect(src).not.toMatch(/new Date\(/);
    expect(src).not.toMatch(/Date\.UTC/);
  });
});
