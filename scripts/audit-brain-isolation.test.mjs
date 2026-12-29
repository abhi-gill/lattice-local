import test from "node:test";
import assert from "node:assert/strict";
import { RULES, FIXTURES, CREDENTIAL_READERS, memCtx, selfTest, stripNeg, run } from "./audit-brain-isolation.mjs";

for (const rule of RULES) {
  test(`${rule.id}: flags violating fixture and accepts conforming one`, () => {
    const fx = FIXTURES[rule.id];
    assert.ok(fx, "fixtures defined");
    assert.deepEqual(rule.check(memCtx(fx.ok)).filter((f) => f.status === "FAIL"), []);
    assert.ok(rule.check(memCtx(fx.bad)).some((f) => f.status === "FAIL"));
  });
}

test("rules whose targets do not exist FAIL (no PENDING state), not pass", () => {
  for (const id of ["R3", "R4", "R6", "R8", "R10", "R11"]) {
    const r = RULES.find((x) => x.id === id).check(memCtx({}));
    assert.ok(r.length && r.every((f) => f.status === "FAIL"), id);
  }
});

test("there are twelve rules R1-R12", () => assert.deepEqual(RULES.map((r) => r.id), Array.from({ length: 12 }, (_, i) => `R${i + 1}`)));

test("stripNeg removes only neg_-guarded statements and blocks", () => {
  const src = '#[cfg(feature = "neg_x")]\nlet a = f(1);\nlet keep = 2;\n#[cfg(feature = "neg_y")]\nfn m() { if x { y(); } }\n#[cfg(not(feature = "neg_z"))]\nlet safe = 3;';
  const out = stripNeg(src);
  assert.ok(out.includes("let keep = 2;") && out.includes("let safe = 3;"));
  assert.ok(!out.includes("f(1)") && !out.includes("fn m"));
});

test("R12 flags a format placeholder naming a secret", () => {
  const r12 = RULES.find((x) => x.id === "R12");
  const f = { "src-tauri/crates/brain-client/src/x.rs": 'tracing::debug!("got {token}");' };
  assert.ok(r12.check(memCtx(f)).some((x) => x.status === "FAIL"));
});

test("R9 flags neg_ in a release workflow and in tauri.conf.json", () => {
  const r9 = RULES.find((x) => x.id === "R9");
  assert.ok(r9.check(memCtx({ "src-tauri/Cargo.toml": "[features]", ".github/workflows/release.yml": "run: cargo build --features neg_log_secret" })).some((x) => x.status === "FAIL"));
  assert.ok(r9.check(memCtx({ "src-tauri/Cargo.toml": "[features]", "src-tauri/tauri.conf.json": '{"features":["neg_x"]}' })).some((x) => x.status === "FAIL"));
});

test("the real repository passes every rule with zero findings", () => {
  for (const r of run()) assert.deepEqual(r.findings, [], `${r.id}: ${JSON.stringify(r.findings)}`);
});

test("selfTest has no problems", () => assert.deepEqual(selfTest(), []));

test("R1 allowlist is exactly auth.rs and oauth.rs", () => {
  assert.deepEqual(
    CREDENTIAL_READERS.map((f) => f.split("/").pop()),
    ["auth.rs", "oauth.rs"],
  );
  const bc = "src-tauri/crates/brain-client/src";
  const r1 = RULES.find((x) => x.id === "R1");
  const third = { [`${bc}/auth.rs`]: "fn a(){}", [`${bc}/oauth.rs`]: "fn o(){}", [`${bc}/transport.rs`]: "use secrets::SecretStore;\nfn t(s:&SecretStore){ s.get(&k); }" };
  assert.ok(r1.check(memCtx(third)).some((f) => f.status === "FAIL"), "a third reader must fail");
});
