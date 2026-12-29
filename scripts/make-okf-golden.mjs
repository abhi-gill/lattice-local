#!/usr/bin/env node
// Generates fixtures/okf-golden/{expected.json,datetime-cases.json} from the REAL Node OKF
// linter (the oracle) under a pinned clock. `--check` regenerates in memory and fails on drift
// or if any v0.2 rule never fires. Read-only with respect to the source vault.
//
// Oracle: env OKF_ORACLE_ROOT (a checkout containing scripts/okf-lint.mjs), else a pinned-SHA
// clone made by scripts/prepare-fixture-vault.sh into a temp dir. Prints counts only.
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(HERE, "..");
const GOLDEN = join(REPO, "fixtures/okf-golden");
const CLOCK = join(HERE, "okf-fixed-clock.mjs");
const FIXED_NOW_ISO = "2026-10-25T12:00:00.000Z";
const CHECK = process.argv.includes("--check");

function fail(msg) {
  console.error(`make-okf-golden: ${msg}`);
  process.exit(1);
}

if (!process.versions.node.startsWith("22.")) {
  fail(`Node 22 required for the V8 datetime verdicts (running ${process.versions.node})`);
}

const ref = readFileSync(join(REPO, "fixtures/FIXTURE_VAULT_REF"), "utf8").trim();
let oracleRoot = process.env.OKF_ORACLE_ROOT;
let tmp = null;
if (!oracleRoot) {
  // realpath: the oracle's main-module guard compares argv[1] to a realpath (macOS /var -> /private/var)
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "okf-oracle-")));
  oracleRoot = join(tmp, "clone");
  const r = spawnSync("bash", [join(HERE, "prepare-fixture-vault.sh"), oracleRoot], { encoding: "utf8" });
  if (r.status !== 0) fail(`could not prepare pinned oracle clone: ${r.stderr.trim()}`);
}
process.on("exit", () => {
  if (tmp) rmSync(tmp, { recursive: true, force: true });
});
const LINT = join(oracleRoot, "scripts/okf-lint.mjs");
const VENDOR = join(oracleRoot, "scripts/vendor/okf-lint.mjs");
if (!existsSync(LINT) || !existsSync(VENDOR)) fail("oracle clone lacks scripts/okf-lint.mjs");

// ---- per-vault oracle runs ------------------------------------------------
const vaultNames = readdirSync(GOLDEN, { withFileTypes: true })
  .filter((d) => d.isDirectory() && d.name.startsWith("vault"))
  .map((d) => d.name)
  .sort();
if (vaultNames.length === 0) fail("no golden vaults found");

const vaults = {};
for (const name of vaultNames) {
  const root = join(GOLDEN, name);
  const r = spawnSync(process.execPath, ["--import", pathToFileURL(CLOCK).href, LINT, "--root", root, "--format", "json"], {
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  // exit 1 = errors present (normal); exit 2 = usage/runtime error (abort)
  if (r.status !== 0 && r.status !== 1) fail(`oracle aborted on ${name} (exit ${r.status})`);
  let out;
  try {
    out = JSON.parse(r.stdout);
  } catch {
    fail(`oracle produced non-JSON for ${name}`);
  }
  for (const d of out.diagnostics) {
    if (/^(?:\/|[A-Za-z]:|\\)/.test(d.filePath) || d.filePath.split("/").includes("..")) {
      fail(`absolute or escaping filePath in ${name}: ${d.filePath}`);
    }
    if (d.message.includes(GOLDEN) || d.message.includes(root)) fail(`absolute path in a message in ${name}`);
  }
  vaults[name] = {
    diagnostics: out.diagnostics,
    errorCount: out.errorCount,
    warningCount: out.warningCount,
    version: out.version,
    files: out.files,
    excluded: out.excluded,
  };
}

// ---- rule coverage ---------------------------------------------------------
const vendor = await import(pathToFileURL(VENDOR).href);
const allRuleIds = vendor.getRuleSet("0.2").map((r) => r.meta.id);
const fired = new Set();
for (const v of Object.values(vaults)) for (const d of v.diagnostics) fired.add(d.ruleId);
const never = allRuleIds.filter((id) => !fired.has(id));
if (never.length > 0) fail(`rules never fired by the corpus: ${never.join(", ")}`);

const expected = { fixedNow: FIXED_NOW_ISO, oracleRef: ref, ruleIds: allRuleIds, vaults };

// ---- Date.parse verdict table (Node 22 / V8) --------------------------------
const src = readFileSync(VENDOR, "utf8");
const m = /function isIso8601DateTime\(value\) \{\s*const re = (\/.+\/);/.exec(src);
if (!m) fail("could not locate isIso8601DateTime regex in the oracle");
const ISO_RE = new Function(`return ${m[1]}`)();
const verdict = (v) => ISO_RE.test(v) && !Number.isNaN(Date.parse(v));
const strings = [
  "2026-01-01", "2026-02-30", "2026-02-29", "2024-02-29", "2026-04-31", "2026-13-01", "2026-00-10", "2026-01-32", "2026-01-00",
  "2026-01-01T00:00", "2026-01-01T00:00:00", "2026-01-01T00:00:00Z", "2026-01-01T00:00Z", "2026-01-01T23:59:59Z",
  "2026-01-01T24:00:00", "2026-01-01T24:00:00Z", "2026-01-01T24:00:00.000Z", "2026-01-01T24:00:01", "2026-01-01T24:01:00",
  "2026-01-01T25:00:00", "2026-01-01T00:60:00", "2026-01-01T00:00:60", "2026-01-01T00:59:59", "2026-01-01T00:00:59",
  "2026-01-01T00:00:00+00:00", "2026-01-01T00:00:00+23:59", "2026-01-01T00:00:00+24:00", "2026-01-01T00:00:00+25:00",
  "2026-01-01T00:00:00-24:00", "2026-01-01T00:00:00+05:30", "2026-01-01T00:00:00+0530", "2026-01-01T00:00:00-0100",
  "2026-01-01T00:00:00+05:60", "2026-01-01T00:00:00+0560", "2026-01-01T00:00:00+2400",
  "2026-01-01 00:00", "2026-01-01 00:00:00", "2026-01-01 00:00:00Z", "2026-01-01 00:00:00+05:30",
  "2026-01-01T00:00:00.1Z", "2026-01-01T00:00:00.123Z", "2026-01-01T00:00:00.123456789Z", "2026-01-01T00:00:00.Z",
  "2026-01-01T00:00:00.5", "2026-01-01T00:00.5", "2026-01-01T00:00:00,5Z",
  "2026-01-01t00:00:00Z", "2026-01-01T00:00:00z", "2026-01-01T0:00:00Z", "2026-01-01T00:00:00 Z",
  "", " ", " 2026-01-01", "2026-01-01 ", "2026-1-1", "26-01-01", "20260101", "2026/01/01", "2026-01-01T",
  "0000-01-01", "0001-01-01T00:00:00Z", "9999-12-31T23:59:59Z", "10000-01-01", "2026-01-01Z", "2026-01-01+00:00",
  "1999-12-31T00:00:00Z", "2100-01-02T00:00:00Z", "yesterday", "2026-01-01T00:00:00ZZ",
];
const cases = strings.map((value) => ({ value, valid: verdict(value) }));
if (cases.length < 55 || !cases.some((c) => c.valid) || !cases.some((c) => !c.valid)) fail("datetime table too small or one-sided");
const verdictOf = (v) => cases.find((c) => c.value === v)?.valid;
if (verdictOf("2026-02-30") !== true || verdictOf("2026-01-01T00:00:00+25:00") !== false) {
  fail("datetime table lost its V8 anchors (2026-02-30 valid, +25:00 invalid)");
}
const datetime = { nodeMajor: 22, regex: m[1], cases };

// ---- write or check --------------------------------------------------------
const files = {
  "expected.json": JSON.stringify(expected, null, 2) + "\n",
  "datetime-cases.json": JSON.stringify(datetime, null, 2) + "\n",
};
let drift = 0;
for (const [fname, text] of Object.entries(files)) {
  const p = join(GOLDEN, fname);
  if (CHECK) {
    if (!existsSync(p) || readFileSync(p, "utf8") !== text) {
      console.error(`DRIFT: ${fname} differs from regenerated oracle output`);
      drift++;
    }
  } else {
    writeFileSync(p, text);
  }
}
for (const [name, v] of Object.entries(vaults)) {
  console.log(`${name}: files=${v.files} excluded=${v.excluded} errors=${v.errorCount} warnings=${v.warningCount}`);
}
console.log(`rules fired: ${fired.size}/${allRuleIds.length}; datetime cases: ${cases.length} (${cases.filter((c) => c.valid).length} valid)`);
if (drift > 0) process.exit(1);
console.log(CHECK ? "check ok" : "written");
