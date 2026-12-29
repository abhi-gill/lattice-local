import { describe, expect, it } from "vitest";
import goldenJson from "../../../fixtures/grammar-golden/cases.json";
import { extractMetadata } from "./extract";

interface GoldenCase {
  id: string;
  note: string;
  input: string;
  expect: Record<string, unknown>;
}

const cases = goldenJson as unknown as GoldenCase[];

describe("grammar-golden corpus (TS extractor)", () => {
  it("loads the corpus", () => {
    expect(cases.length).toBeGreaterThan(0);
  });

  for (const c of cases) {
    it(`${c.id}: ${c.note}`, () => {
      const got = extractMetadata(c.input) as unknown as Record<string, unknown>;
      for (const key of Object.keys(c.expect)) expect(got[key], key).toEqual(c.expect[key]);
    });
  }
});
