// Scanner --check gate (PLGN-05 crit 1 & 4; Pitfall 3 CI rule, Pitfall 10 pin).
//
// Proves the MECHANICAL guard end-to-end by invoking the real CLI
// (scripts/scan-plugin-api.mjs --check <root>) against a controlled temp corpus: a surface whose
// obsidian exports are all implemented-or-declared-unsupported PASSES (exit 0); adding a single
// undeclared obsidian export FAILS (exit non-zero) and names the offending member. This is the gate
// that a future shim change or plugin re-pin can't silently drop support (silent partial impossible).
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { afterAll, describe, it, expect } from "vitest";

const SCANNER = resolve(process.cwd(), "scripts/scan-plugin-api.mjs");
const tmpRoots: string[] = [];

function corpus(surfaces: Record<string, { exports: string[] }>): string {
  const root = mkdtempSync(join(tmpdir(), "lattice-scan-gate-"));
  tmpRoots.push(root);
  for (const [id, surface] of Object.entries(surfaces)) {
    const dir = join(root, id);
    mkdirSync(dir, { recursive: true });
    writeFileSync(
      join(dir, "plugin-api-surface.json"),
      JSON.stringify({ exports: surface.exports, instanceMembers: [], requireTargets: ["obsidian"] }),
    );
  }
  return root;
}

/** Run the scanner --check against `root`; return {code, stderr}. */
function runCheck(root: string): { code: number; stderr: string } {
  try {
    execFileSync("node", [SCANNER, "--check", root], { stdio: "pipe" });
    return { code: 0, stderr: "" };
  } catch (e) {
    const err = e as { status?: number; stderr?: { toString(): string } | string };
    return { code: err.status ?? 1, stderr: err.stderr?.toString() ?? "" };
  }
}

afterAll(() => {
  for (const r of tmpRoots) rmSync(r, { recursive: true, force: true });
});

describe("scan-plugin-api.mjs --check gate", () => {
  it("PASSES when every used obsidian export is implemented or declared unsupported", () => {
    // Plugin/Notice/TextFileView implemented; htmlToMarkdown declared unsupported.
    const root = corpus({
      "ok-plugin": { exports: ["Plugin", "Notice", "TextFileView", "htmlToMarkdown"] },
    });
    expect(runCheck(root).code).toBe(0);
  });

  it("FAILS and names the offending member when an undeclared obsidian export is used", () => {
    const root = corpus({
      "sneaky-plugin": { exports: ["Plugin", "aBrandNewUndeclaredObsidianApi"] },
    });
    const { code, stderr } = runCheck(root);
    expect(code).not.toBe(0);
    expect(stderr).toContain("aBrandNewUndeclaredObsidianApi");
    expect(stderr).toContain("sneaky-plugin");
  });

  it("PASSES over the committed synthetic corpus (the CI baseline, no real artifacts needed)", () => {
    const root = resolve(process.cwd(), "fixtures/plugins/synthetic");
    expect(runCheck(root).code).toBe(0);
  });
});
