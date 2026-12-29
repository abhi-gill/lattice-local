// E2E ciphertext-only audit (03-04 skeleton; completed 03-15). The plain CLI drives the real
// sync-core `e2e_integration` suite with an env flag that writes the custom sync server's raw blob
// store to a temp file, then greps that dump for any plaintext path/content canary — the server must
// store CIPHERTEXT ONLY (D-06/D-07). It is counts-only: it NEVER prints the dump itself, only the
// number of canary hits (and the known canary names it checked). `--self-test` exercises the canary
// scanner against in-memory fixtures (one with a canary -> flagged; one ciphertext-only -> clean).
//   node scripts/audit-e2e-ciphertext.mjs              audit the REAL server raw-store dump
//   node scripts/audit-e2e-ciphertext.mjs --self-test  prove the canary scanner on fixtures
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

/** Plaintext markers the test harness seeds into the vault before an E2E sync. If ANY of these
 *  appears in the server's raw-store dump, the server saw plaintext — a catastrophic E2E failure
 *  (D-06/D-07). These MUST stay in sync with the canaries seeded in
 *  `src-tauri/crates/sync-core/tests/e2e_integration.rs` (CANARY_PATH / CANARY_BODY). */
export const CANARIES = Object.freeze([
  "Secret/Diary.md", // the seeded canary PATH (D-06: the server must never see a plaintext path)
  "PLAINTEXT-CANARY",
  "lattice-plaintext-canary",
  "MOCs/HowThisWorks.canvas",
  "# Secret Note",
]);

/** Scan a raw-store dump for plaintext canaries. Returns a finding per canary present (empty = the
 *  dump is ciphertext-only, as required). Operates on counts only — it names the known canary it
 *  matched, never any surrounding dump bytes. */
export function scanDump(text, canaries = CANARIES) {
  const hay = String(text ?? "");
  return canaries.filter((c) => hay.includes(c)).map((c) => `plaintext canary present in raw-store dump: ${JSON.stringify(c)}`);
}

/** In-memory fixtures: one dump that leaked a plaintext canary, one that is ciphertext-only. */
export const FIXTURES = Object.freeze({
  canary: "file_id=ac1f blob=PLAINTEXT-CANARY-note-body\nfile_id=be22 blob=age-encryption...\n",
  clean: "file_id=ac1f blob=YWdlLWVuY3J5cHRpb24ub3JnL3YxCi0+IFgyNTUxOSByCg==\nfile_id=be22 blob=w7bDpsOJw5rDpg==\n",
});

export function selfTest() {
  const problems = [];
  if (scanDump(FIXTURES.canary).length === 0) problems.push("canary fixture was NOT flagged (scanner missed a plaintext leak)");
  if (scanDump(FIXTURES.clean).length !== 0) problems.push("ciphertext-only fixture was wrongly flagged");
  return problems;
}

/** Drive the real `e2e_integration` dump test to capture the server's persisted bytes to a temp
 *  file, then scan them. Returns `{ ok, findings }`; throws with a clear message if the dump could
 *  not be produced. The dump is read as `latin1` so binary ciphertext is compared byte-for-byte
 *  against the ASCII canaries, and it is deleted afterwards. The dump is NEVER printed. */
export function auditRealStore() {
  const srcTauri = path.resolve(__dirname, "..", "src-tauri");
  const dumpFile = path.join(os.tmpdir(), `lattice-e2e-dump-${process.pid}-${Date.now()}.bin`);
  try {
    execFileSync(
      "cargo",
      ["test", "-p", "sync-core", "--test", "e2e_integration", "emit_raw_store_dump_for_audit", "--", "--exact"],
      {
        cwd: srcTauri,
        // Pass the capture path + CARGO_INCREMENTAL=0 (disk discipline). stdout is discarded so the
        // dump can never leak to the console; cargo build/test errors still surface on stderr.
        env: { ...process.env, LATTICE_E2E_DUMP: dumpFile, CARGO_INCREMENTAL: "0" },
        stdio: ["ignore", "ignore", "inherit"],
      },
    );
    if (!fs.existsSync(dumpFile)) {
      throw new Error("the e2e_integration dump test did not produce a raw-store dump");
    }
    const dump = fs.readFileSync(dumpFile, "latin1");
    const findings = scanDump(dump);
    return { ok: findings.length === 0, findings };
  } finally {
    try {
      fs.unlinkSync(dumpFile);
    } catch {
      /* best-effort cleanup */
    }
  }
}

function main() {
  if (process.argv.includes("--self-test")) {
    const problems = selfTest();
    for (const p of problems) console.error(`SELF-TEST FAIL ${p}`);
    console.log(problems.length ? "audit-e2e-ciphertext self-test FAILED" : "audit-e2e-ciphertext self-test ok (canary flagged, ciphertext clean)");
    process.exit(problems.length ? 1 : 0);
  }

  let result;
  try {
    result = auditRealStore();
  } catch (e) {
    console.error(`audit-e2e-ciphertext FAIL: ${e && e.message ? e.message : "could not run the e2e_integration dump test"}`);
    process.exit(1);
  }

  if (!result.ok) {
    console.error(`audit-e2e-ciphertext FAIL: ${result.findings.length} plaintext canary hit(s) in the server raw store (D-06/D-07)`);
    for (const f of result.findings) console.error(`  - ${f}`);
    process.exit(1);
  }
  console.log(`audit-e2e-ciphertext ok: server raw store is ciphertext-only (${CANARIES.length} canaries checked, 0 hits)`);
  process.exit(0);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
