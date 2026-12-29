// Per-rule fixtures for the completed plugin boundary audit (05-21). Mirrors
// audit-brain-isolation.test.mjs: every rule must FLAG a violating fixture and ACCEPT a conforming
// one, the real repository must pass every rule with zero findings, and the self-test is clean.
import test from "node:test";
import assert from "node:assert/strict";
import { RULES, FIXTURES, memCtx, selfTest, run, PLUGIN_COMMANDS } from "./audit-plugin-gate.mjs";

for (const rule of RULES) {
  test(`${rule.id}: flags a violating fixture and accepts a conforming one`, () => {
    const fx = FIXTURES[rule.id];
    assert.ok(fx, `${rule.id} has fixtures`);
    assert.deepEqual(
      rule.check(memCtx(fx.ok)).filter((f) => f.status === "FAIL"),
      [],
      `${rule.id} conforming fixture must pass`,
    );
    assert.ok(
      rule.check(memCtx(fx.bad)).some((f) => f.status === "FAIL"),
      `${rule.id} violating fixture must be caught`,
    );
  });
}

test("the audit has exactly seven rules P1-P7 and none is PENDING", () => {
  assert.deepEqual(RULES.map((r) => r.id), Array.from({ length: 7 }, (_, i) => `P${i + 1}`));
  assert.ok(!RULES.some((r) => r.pending), "no rule may carry a PENDING flag after 05-21");
});

test("the register-once surface is exactly ten plugin_ commands (D-04)", () => {
  assert.equal(PLUGIN_COMMANDS.length, 10);
  assert.ok(PLUGIN_COMMANDS.every((c) => c.startsWith("plugin_")));
  assert.ok(!PLUGIN_COMMANDS.some((c) => /token|secret|password/i.test(c)), "no secret-shaped command name");
});

test("P6 catches a direct @tauri-apps import even when the file also comments about it", () => {
  const p6 = RULES.find((r) => r.id === "P6");
  const f = { "src/plugin-host/x.ts": '// @tauri-apps must only be reached via src/ipc\nimport { invoke } from "@tauri-apps/api/core";' };
  assert.ok(p6.check(memCtx(f)).some((x) => x.status === "FAIL"), "import must be caught");
  const commentOnly = { "src/plugin-host/x.ts": '// this module never imports @tauri-apps/* directly\nimport { x } from "../ipc/plugins";' };
  assert.deepEqual(p6.check(memCtx(commentOnly)).filter((x) => x.status === "FAIL"), [], "a comment mention must NOT trip the rule");
});

test("P7 flags neg_ in a default set and in a release workflow but allows run-negative-controls.sh", () => {
  const p7 = RULES.find((r) => r.id === "P7");
  assert.ok(
    p7.check(memCtx({ "src-tauri/Cargo.toml": '[features]\ndefault = ["neg_plugin_fs_escape"]\n' })).some((x) => x.status === "FAIL"),
    "neg_ in default = [...] must fail",
  );
  assert.ok(
    p7.check(memCtx({ "src-tauri/Cargo.toml": "[features]\n", ".github/workflows/release.yml": "run: cargo build --features neg_plugin_skip_hash" })).some((x) => x.status === "FAIL"),
    "neg_ in a release workflow must fail",
  );
  assert.deepEqual(
    p7
      .check(memCtx({ "src-tauri/Cargo.toml": "[features]\ndefault = []\n", "scripts/run-negative-controls.sh": "cargo test --features neg_plugin_skip_hash" }))
      .filter((x) => x.status === "FAIL"),
    [],
    "the negative-control runner is allowed to build neg_ features",
  );
});

test("the real repository passes every rule with zero findings", () => {
  for (const r of run()) assert.deepEqual(r.findings, [], `${r.id}: ${JSON.stringify(r.findings)}`);
});

test("selfTest reports no problems", () => assert.deepEqual(selfTest(), []));
