// Theme tokens in the Fleets view (LCC-28). The recording-gaps popover was white with light text because
// `var(--bg-secondary, #fff)` named a variable the app never defined. This guards the Fleets components as sources:
//   - every var(--name) they use is defined in src/app/shell.css;
//   - no var() carries a hard-coded colour fallback;
//   - no literal white.
// The sources are read with ?raw, so nothing is rendered and nothing reaches a server.
import { describe, it, expect } from "vitest";
import { readFileSync } from "node:fs";
import path from "node:path";

// Read as text from disk: CSS imports come back empty under this vitest config.
const shellCss = readFileSync(path.resolve(__dirname, "../../app/shell.css"), "utf8");

const components = import.meta.glob("./*.svelte", { query: "?raw", import: "default", eager: true }) as Record<string, string>;

const defined = new Set([...shellCss.matchAll(/(--[a-zA-Z0-9-]+)\s*:/g)].map((m) => m[1]));

describe("Fleets view theme tokens", () => {
  it("every var(--name) in the Fleets components is defined in shell.css", () => {
    const missing: string[] = [];
    for (const [file, text] of Object.entries(components)) {
      for (const m of text.matchAll(/var\(\s*(--[a-zA-Z0-9-]+)/g)) {
        if (!defined.has(m[1])) missing.push(`${file}: ${m[1]}`);
      }
    }
    expect(missing).toEqual([]);
  });

  it("no var() carries a hard-coded colour fallback", () => {
    const found: string[] = [];
    for (const [file, text] of Object.entries(components)) {
      for (const m of text.matchAll(/var\(\s*--[a-zA-Z0-9-]+\s*,\s*(#[0-9a-fA-F]{3,8})/g)) {
        found.push(`${file}: ${m[0]}`);
      }
    }
    expect(found).toEqual([]);
  });

  it("no component uses literal white (#fff, #ffffff or the word white as a colour)", () => {
    const found: string[] = [];
    for (const [file, text] of Object.entries(components)) {
      for (const m of text.matchAll(/#fff(?:fff)?\b|:\s*white\b/gi)) {
        found.push(`${file}: ${m[0]}`);
      }
    }
    expect(found).toEqual([]);
  });

  it("the scan is not vacuous: the sources and the token list were read", () => {
    expect(Object.keys(components).some((f) => f.endsWith("EventCoverage.svelte"))).toBe(true);
    expect(defined.has("--bg-side")).toBe(true);
    expect(defined.has("--bg-secondary")).toBe(false);
  });
});
