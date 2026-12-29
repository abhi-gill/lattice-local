// Live differential: the REAL Node okf-lint against the TS engine on a pinned markdown vault
// fixture (and, opt-in via LATTICE_OWNER_VAULT, on the owner vault with COUNTS-ONLY output).
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { lintVault } from "./lint";
import type { LintResult } from "./lint";
import { FIXED_NOW, readVaultDir } from "./testing/read-vault-dir";

const REPO = process.cwd(); // vitest runs from the repo root
const TEMPLATE = process.env["FIXTURE_VAULT_SRC"] ?? join(homedir(), "Github/okf-vault-fixture");
const OWNER = process.env["LATTICE_OWNER_VAULT"];
const haveTemplate = existsSync(join(TEMPLATE, ".git"));
const CLOCK = `file://${join(REPO, "scripts/okf-fixed-clock.mjs")}`;

type OracleOut = Omit<LintResult, "skippedNotUtf8">;

const tuple = (d: LintResult["diagnostics"][number]): unknown[] => [
  d.ruleId,
  d.severity,
  d.message,
  d.filePath,
  d.line,
  d.column,
];

/** Oracle exits 1 when errors exist: read stdout regardless of status; 2 is a real failure. */
function runOracle(oracleScript: string, root: string): OracleOut {
  const r = spawnSync(
    process.execPath,
    ["--import", CLOCK, oracleScript, "--root", root, "--format", "json"],
    { encoding: "utf8", maxBuffer: 256 * 1024 * 1024 },
  );
  if (r.status !== 0 && r.status !== 1) throw new Error(`oracle failed (exit ${String(r.status)})`);
  if (!r.stdout) throw new Error(`oracle empty stdout: status=${String(r.status)} signal=${String(r.signal)} err=${String(r.error)} stderr=${r.stderr.slice(0, 300)}`);
  return JSON.parse(r.stdout) as OracleOut;
}

function compare(root: string, oracle: OracleOut): { match: boolean; ts: LintResult } {
  const ts = lintVault(readVaultDir(root, FIXED_NOW));
  const match =
    JSON.stringify(ts.diagnostics.map(tuple)) === JSON.stringify(oracle.diagnostics.map(tuple)) &&
    ts.files === oracle.files &&
    ts.excluded === oracle.excluded &&
    ts.errorCount === oracle.errorCount &&
    ts.warningCount === oracle.warningCount &&
    JSON.stringify(ts.version) === JSON.stringify(oracle.version);
  return { match, ts };
}

describe.skipIf(!haveTemplate)("differential vs Node okf-lint on the pinned template clone", () => {
  let tmp = "";
  let clone = "";
  let oracle: OracleOut;

  beforeAll(() => {
    // realpath: the oracle only runs main() when argv[1] equals its realpath-resolved module URL
    // (macOS tmpdir is a symlink).
    tmp = realpathSync(mkdtempSync(join(tmpdir(), "lattice-okf-diff-")));
    clone = join(tmp, "vault");
    const p = spawnSync("bash", [join(REPO, "scripts/prepare-fixture-vault.sh"), clone], { encoding: "utf8" });
    if (p.status !== 0) throw new Error("could not prepare pinned fixture clone");
    oracle = runOracle(join(clone, "scripts/okf-lint.mjs"), clone);
  }, 120_000);

  afterAll(() => {
    if (tmp) rmSync(tmp, { recursive: true, force: true });
  });

  it("TS engine equals the Node linter (diagnostics, counts, version)", () => {
    const { match, ts } = compare(clone, oracle);
    console.log(`template: files=${ts.files} excluded=${ts.excluded} errors=${ts.errorCount} warnings=${ts.warningCount} match=${String(match)}`);
    expect(ts.diagnostics.map(tuple)).toEqual(oracle.diagnostics.map(tuple));
    expect(match).toBe(true);
  });

  it("pins the template oracle: 23 files, 14 excluded, 1 error in _System/Jobs/ado-sync.md", () => {
    expect(oracle.files).toBe(23);
    expect(oracle.excluded).toBe(14);
    expect(oracle.errorCount).toBe(1);
    const err = oracle.diagnostics.find((d) => d.severity === "error");
    expect(err?.ruleId).toBe("frontmatter-parseable");
    expect(err?.filePath).toBe("_System/Jobs/ado-sync.md");
    expect(err?.line).toBe(1);
  });

  it("has no in-scope dotted file (hazard 6)", () => {
    const input = readVaultDir(clone, FIXED_NOW);
    const dotted = input.files
      .map((f) => f.relPath)
      .filter((p) => p.toLowerCase().endsWith(".md"))
      .filter((p) => (p.split("/").pop() as string).startsWith("."))
      .filter((p) => !p.split("/").slice(0, -1).some((s) => s.startsWith(".")));
    expect(dotted).toEqual([]);
  });
});

describe.skipIf(!OWNER || !existsSync(resolve(OWNER, "scripts/okf-lint.mjs")))("owner vault (opt-in, counts only)", () => {
  it("TS engine equals the Node linter", () => {
    const root = resolve(OWNER as string);
    const oracle = runOracle(join(root, "scripts/okf-lint.mjs"), root);
    const { match, ts } = compare(root, oracle);
    console.log(`owner: files=${ts.files} excluded=${ts.excluded} errors=${ts.errorCount} warnings=${ts.warningCount} match=${String(match)}`);
    expect(match).toBe(true);
  });
});
