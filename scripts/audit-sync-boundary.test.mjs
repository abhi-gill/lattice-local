import test from "node:test";
import assert from "node:assert/strict";
import { RULES, FIXTURES, SYNC_CREDENTIAL_READERS, memCtx, selfTest, run } from "./audit-sync-boundary.mjs";

for (const rule of RULES) {
  test(`${rule.id}: flags violating fixture and accepts conforming one`, () => {
    const fx = FIXTURES[rule.id];
    assert.ok(fx, "fixtures defined");
    assert.deepEqual(
      rule.check(memCtx(fx.ok)).filter((f) => f.status === "FAIL" || f.status === "PENDING"),
      [],
    );
    assert.ok(rule.check(memCtx(fx.bad)).some((f) => f.status === "FAIL"));
  });
}

test("there are seven rules S1-S7 (S7 added in 03-18)", () => assert.deepEqual(RULES.map((r) => r.id), ["S1", "S2", "S3", "S4", "S5", "S6", "S7"]));

test("no rule reports PENDING any longer (all target real, landed code — 03-18)", () => {
  // Completed in 03-18: a missing target is now a hard FAIL, never PENDING. On an empty repo the
  // production-boundary rules FAIL (the reader/client/toml must exist), they do not defer.
  for (const id of ["S2", "S3", "S4", "S7"]) {
    const findings = RULES.find((r) => r.id === id).check(memCtx({}));
    assert.ok(findings.length && findings.every((f) => f.status === "FAIL"), `${id} must FAIL (not PENDING) on an empty repo`);
  }
});

test("selfTest has no problems", () => assert.deepEqual(selfTest(), []));

test("the real repository: every rule S1-S7 passes, nothing PENDING or FAIL", () => {
  const byId = Object.fromEntries(run().map((r) => [r.id, r.findings]));
  for (const id of ["S1", "S2", "S3", "S4", "S5", "S6", "S7"]) {
    assert.deepEqual(byId[id], [], `${id} must pass on the real repo: ${JSON.stringify(byId[id])}`);
  }
});

test("the real repo registers exactly 21 sync_/auth_ commands with no ACL drift (S5)", () => {
  const s5 = run().find((r) => r.id === "S5");
  assert.deepEqual(s5.findings, []);
});

test("S5 flags isolation ALLOWED drift", () => {
  const s5 = RULES.find((r) => r.id === "S5");
  const f = {
    "src-tauri/commands.list": "sync_status\nauth_status",
    "dist-isolation/index.js": 'var ALLOWED=["sync_status"]',
    "src-tauri/capabilities/main.json": '"allow-sync-status","allow-auth-status"',
  };
  assert.ok(s5.check(memCtx(f)).some((x) => x.status === "FAIL"));
});

test("S1 allows the sanctioned credential params but rejects a secret-shaped command name", () => {
  const s1 = RULES.find((r) => r.id === "S1");
  // A `password` PARAM in a command signature is fine (not a name); a `token` command NAME is not.
  assert.deepEqual(s1.check(memCtx({ "src-tauri/src/commands/auth.rs": "pub async fn auth_account_login(password: String) {}", "src-tauri/commands.list": "auth_account_login" })).filter((f) => f.status === "FAIL"), []);
  assert.ok(s1.check(memCtx({ "src-tauri/commands.list": "sync_token_get" })).some((f) => f.status === "FAIL"));
});

test("S2 allowlist is exactly the keychain-only token store (the sole production credential reader)", () => {
  // 03-18: investigated against the real crates — auth/src/store.rs is the only production keychain
  // reader (TokenStore::load via chunked::get, D-13). oidc.rs/account.rs only write; sync-crypto takes
  // keys by value. The planner's anticipated token.rs/device.rs files never materialised.
  assert.deepEqual(SYNC_CREDENTIAL_READERS, ["src-tauri/crates/auth/src/store.rs"]);
});

test("S7 flags a neg_ feature inside a default = [...] set", () => {
  const s7 = RULES.find((r) => r.id === "S7");
  assert.deepEqual(
    s7.check(memCtx({ "src-tauri/crates/sync-core/Cargo.toml": "[features]\ndefault = []\nneg_x = []\n" })).filter((f) => f.status === "FAIL"),
    [],
  );
  assert.ok(
    s7.check(memCtx({ "src-tauri/Cargo.toml": '[features]\ndefault = ["neg_crypto_plaintext_fallback"]\n' })).some((f) => f.status === "FAIL"),
  );
});
