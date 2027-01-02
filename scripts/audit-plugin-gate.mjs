// Static boundary audit for the plugin broker surface (Phase 5; D-02/D-03/D-04/D-05). Modeled on
// audit-brain-isolation.mjs. Prints PASS / FAIL per rule and exits non-zero on any FAIL.
//
//   node scripts/audit-plugin-gate.mjs              audit the repo
//   node scripts/audit-plugin-gate.mjs --self-test  run every rule on a conforming + a violating fixture
//
// Skeleton contract (05-04): rules P1-P5 were ACTIVE from the start. 05-21 COMPLETES the audit —
// P6 (src/plugin-host imports only src/ipc) is now ACTIVE, P7 forbids any `neg_` negative-control
// feature from shipping in a default set / bundle config / release workflow (D-01 honest model:
// the negative controls that PROVE the suite must never be the suite that ships). There is no
// PENDING state any more; a rule whose target is missing FAILS. audit-plugin-gate.test.mjs drives
// every rule with a conforming + violating in-memory fixture.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

/** The D-04 register-once surface: exactly these ten commands. */
export const PLUGIN_COMMANDS = [
  "plugin_list",
  "plugin_install",
  "plugin_activate",
  "plugin_deactivate",
  "plugin_grants_get",
  "plugin_grants_set",
  "plugin_fs",
  "plugin_data",
  "plugin_exec",
  "plugin_http",
];
const BROKERS = ["plugin_fs", "plugin_data", "plugin_exec", "plugin_http"];
const SECRET_SHAPED = /token|secret|password/i;
/** The custom loader scheme (D-02/D-03). It is NOT a Tauri command. */
const SCHEME = "lattice-plugin";
/** The in-realm shim zone that must reach the privileged core ONLY through src/ipc (D-04). */
const SHIM_ZONE = "src/plugin-host";

const fail = (rule, message) => ({ rule, status: "FAIL", message });

/** Strip line + block comments so commentary (the shim zone talks ABOUT @tauri-apps a lot) cannot
 *  satisfy or trip a rule. */
const code = (t) => (t ?? "").replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");

/** A file-system ctx: { read(rel)->string|null, list(relDir)->rel[] (recursive, files only) }. */
export function diskCtx(root) {
  const abs = (rel) => path.join(root, rel);
  return {
    read: (rel) => (fs.existsSync(abs(rel)) && fs.statSync(abs(rel)).isFile() ? fs.readFileSync(abs(rel), "utf8") : null),
    list(rel) {
      const out = [];
      const walk = (d) => {
        if (!fs.existsSync(abs(d))) return;
        for (const e of fs.readdirSync(abs(d), { withFileTypes: true })) {
          const r = `${d}/${e.name}`;
          if (e.isDirectory()) {
            if (e.name !== "target" && e.name !== "node_modules") walk(r);
          } else out.push(r);
        }
      };
      walk(rel);
      return out;
    },
  };
}

/** An in-memory ctx over a `{ relPath: contents }` map (drives the per-rule fixtures + self-test). */
export function memCtx(files) {
  return {
    read: (rel) => (rel in files ? files[rel] : null),
    list: (rel) => Object.keys(files).filter((f) => f.startsWith(rel.endsWith("/") ? rel : `${rel}/`)),
  };
}

/** Non-empty, non-comment lines of commands.list. */
function commandLines(ctx) {
  return (ctx.read("src-tauri/commands.list") ?? "")
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l && !l.startsWith("#"));
}

/** Params text of a `#[tauri::command]` fn `name` in plugins.rs, or null. */
function brokerParams(src, name) {
  const re = new RegExp(`fn\\s+${name}\\s*\\(([\\s\\S]*?)\\)\\s*->`);
  const m = src.match(re);
  return m ? m[1] : null;
}

export const RULES = [
  {
    id: "P1",
    description: "commands.list has the ten plugin_ names and none is secret-shaped (D-04/D-05)",
    check(ctx) {
      const names = commandLines(ctx).filter((n) => n.startsWith("plugin_"));
      const out = [];
      const set = new Set(names);
      for (const c of PLUGIN_COMMANDS) if (!set.has(c)) out.push(fail("P1", `commands.list missing ${c}`));
      for (const n of names) {
        if (!PLUGIN_COMMANDS.includes(n)) out.push(fail("P1", `unexpected plugin command "${n}"`));
        if (SECRET_SHAPED.test(n)) out.push(fail("P1", `secret-shaped command name "${n}"`));
      }
      return out;
    },
  },
  {
    id: "P2",
    description: "ACL agreement: commands.list == capabilities allow-plugin-* == isolation ALLOWED == generate_handler! (count 10)",
    check(ctx) {
      const out = [];
      const listCount = commandLines(ctx).filter((n) => n.startsWith("plugin_")).length;
      const caps = (ctx.read("src-tauri/capabilities/main.json") ?? "").match(/allow-plugin-[\w-]+/g) ?? [];
      const hook = ctx.read("dist-isolation/index.js") ?? "";
      const allowed = (hook.match(/"(plugin_\w+)"/g) ?? []).length;
      const handlers = ((ctx.read("src-tauri/src/lib.rs") ?? "").match(/plugins::plugin_\w+/g) ?? []).length;
      const counts = { "commands.list": listCount, capabilities: caps.length, "dist-isolation ALLOWED": allowed, "generate_handler!": handlers };
      for (const [where, n] of Object.entries(counts)) {
        if (n !== 10) out.push(fail("P2", `${where} has ${n} plugin commands, expected 10`));
      }
      return out;
    },
  },
  {
    id: "P3",
    description: "CSP delta exact: script-src gains lattice-plugin:, form-action 'none', no unsafe-eval (D-02, A3)",
    check(ctx) {
      const out = [];
      let conf;
      try {
        conf = JSON.parse(ctx.read("src-tauri/tauri.conf.json") ?? "null");
      } catch (e) {
        return [fail("P3", `tauri.conf.json invalid JSON (${e.message})`)];
      }
      const csp = conf?.app?.security?.csp ?? {};
      const script = String(csp["script-src"] ?? "");
      if (!/\blattice-plugin:/.test(script)) out.push(fail("P3", "script-src lacks the lattice-plugin: loader scheme"));
      if (/(?<!wasm-)unsafe-eval/.test(JSON.stringify(csp))) out.push(fail("P3", "CSP contains unsafe-eval"));
      if (/https?:\/\/|blob:|\*/.test(script)) out.push(fail("P3", `script-src widened beyond the delta: "${script}"`));
      if (String(csp["form-action"] ?? "") !== "'none'") out.push(fail("P3", "form-action must be 'none' (A3)"));
      return out;
    },
  },
  {
    id: "P4",
    description: "the lattice-plugin scheme is registered in Rust AND is NOT a Tauri command (D-03)",
    check(ctx) {
      const out = [];
      const rs = ctx.list("src-tauri/src").filter((f) => f.endsWith(".rs"));
      const registered = rs.some((f) => {
        const t = ctx.read(f) ?? "";
        return /register_uri_scheme/.test(t) && t.includes(SCHEME);
      });
      if (!registered) out.push(fail("P4", `no register_uri_scheme handler for "${SCHEME}" found in src-tauri/src`));
      if (commandLines(ctx).some((n) => n === SCHEME || n.replace(/-/g, "_") === SCHEME.replace(/-/g, "_"))) {
        out.push(fail("P4", `the "${SCHEME}" scheme must not be a command (D-03)`));
      }
      return out;
    },
  },
  {
    id: "P5",
    description: "broker commands (fs/data/exec/http) take token: String, never a JS plugin id (D-05)",
    check(ctx) {
      const src = ctx.read("src-tauri/src/commands/plugins.rs");
      if (!src) return [fail("P5", "src/commands/plugins.rs missing")];
      const out = [];
      for (const b of BROKERS) {
        const params = brokerParams(src, b);
        if (params === null) {
          out.push(fail("P5", `broker ${b} not found`));
          continue;
        }
        const first = params.split(",")[0]?.split(":")[0]?.trim().replace(/^_/, "");
        if (first !== "token") out.push(fail("P5", `${b} first param must be token, got "${first}"`));
        if (!/token:\s*String/.test(params)) out.push(fail("P5", `${b} token param must be typed String`));
        const kinds = params.split(",").map((p) => p.split(":")[0].trim().replace(/^_/, ""));
        if (kinds.some((p) => p === "id" || p === "plugin_id")) out.push(fail("P5", `${b} must not take a JS plugin id`));
      }
      return out;
    },
  },
  {
    id: "P6",
    description: "src/plugin-host imports only src/ipc — no direct @tauri-apps/* in the in-realm shim zone (D-04)",
    check(ctx) {
      const out = [];
      const files = ctx
        .list(SHIM_ZONE)
        .filter((f) => /\.(ts|tsx|mts|svelte)$/.test(f) && !f.endsWith(".d.ts"));
      if (files.length === 0) out.push(fail("P6", `no shim-zone files found under ${SHIM_ZONE}`));
      // An import/require whose specifier is "@tauri-apps/...". Comments are stripped first so the
      // zone's many explanatory mentions of @tauri-apps do not trip the rule.
      const banned = /(?:\bfrom|\bimport|\brequire\s*\()\s*["'](@tauri-apps\/[^"']+)["']/g;
      for (const f of files) {
        const src = code(ctx.read(f));
        for (const m of src.matchAll(banned)) {
          out.push(fail("P6", `${f} imports ${m[1]} directly — route it through src/ipc (D-04)`));
        }
      }
      return out;
    },
  },
  {
    id: "P7",
    description: "no neg_ negative-control feature in any default set, bundle config, verify script or release workflow (D-01)",
    check(ctx) {
      const out = [];
      const all = ["src-tauri", ".github", "scripts", "package.json"].flatMap((d) => (d === "package.json" ? [d] : ctx.list(d)));
      for (const f of all) {
        const t = ctx.read(f);
        if (!t || !t.includes("neg_")) continue;
        const base = f.split("/").pop();
        if (base === "Cargo.toml") {
          for (const m of t.matchAll(/^\s*default\s*=\s*\[([^\]]*)\]/gm)) {
            if (m[1].includes("neg_")) out.push(fail("P7", `${f}: neg_ feature inside a default = [...] list`));
          }
        } else if (base === "tauri.conf.json" || /^tauri\.[\w.-]*conf\.json$/.test(base)) {
          out.push(fail("P7", `${f}: neg_ feature referenced from bundle config`));
        } else if (/^verify-[\w-]*\.sh$/.test(base)) {
          out.push(fail("P7", `${f}: neg_ feature referenced from a verify script (only run-negative-controls.sh may build them)`));
        } else if (/^release[\w.-]*\.ya?ml$/.test(base)) {
          out.push(fail("P7", `${f}: neg_ feature referenced from a release workflow`));
        } else if (/\.ya?ml$/.test(f) || base === "package.json") {
          t.split("\n").forEach((line, i) => {
            if (line.includes("neg_") && /--release|tauri\s+build|bundle/.test(line)) out.push(fail("P7", `${f}:${i + 1}: neg_ feature on a release/bundle build line`));
          });
        }
      }
      if (!ctx.list("src-tauri").some((f) => f.endsWith("Cargo.toml"))) out.push(fail("P7", "missing target: src-tauri Cargo.toml files"));
      return out;
    },
  },
];

export function run(root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..")) {
  const ctx = diskCtx(root);
  return RULES.map((r) => ({ id: r.id, description: r.description, findings: r.check(ctx) }));
}

/** One conforming and one violating in-memory fixture per rule (drives audit-plugin-gate.test.mjs). */
const tenCommands = PLUGIN_COMMANDS.join("\n");
const tenCaps = `{"permissions":[${PLUGIN_COMMANDS.map((c) => `"allow-${c.replace(/_/g, "-")}"`).join(",")}]}`;
const tenAllowed = PLUGIN_COMMANDS.map((c) => `"${c}"`).join(",");
const tenHandlers = `generate_handler![${PLUGIN_COMMANDS.map((c) => `plugins::${c}`).join(",")}]`;
const okConf = JSON.stringify({ app: { security: { csp: { "script-src": "'self' lattice-plugin:", "form-action": "'none'" } } } });
const okBrokers = BROKERS.map((b) => `#[tauri::command]\npub fn ${b}(token: String, op: Value) -> Result<Value, E> { ok() }`).join("\n");

export const FIXTURES = {
  P1: {
    ok: { "src-tauri/commands.list": `app_info\n${tenCommands}\n` },
    bad: { "src-tauri/commands.list": `${tenCommands.replace("plugin_http", "plugin_http_token")}\n` },
  },
  P2: {
    ok: {
      "src-tauri/commands.list": tenCommands,
      "src-tauri/capabilities/main.json": tenCaps,
      "dist-isolation/index.js": `const ALLOWED=[${tenAllowed}];`,
      "src-tauri/src/lib.rs": tenHandlers,
    },
    bad: {
      "src-tauri/commands.list": tenCommands.split("\n").slice(0, 9).join("\n"),
      "src-tauri/capabilities/main.json": tenCaps,
      "dist-isolation/index.js": `const ALLOWED=[${tenAllowed}];`,
      "src-tauri/src/lib.rs": tenHandlers,
    },
  },
  P3: {
    ok: { "src-tauri/tauri.conf.json": okConf },
    bad: {
      "src-tauri/tauri.conf.json": JSON.stringify({ app: { security: { csp: { "script-src": "'self' 'unsafe-eval'", "form-action": "'self'" } } } }),
    },
  },
  P4: {
    ok: {
      "src-tauri/commands.list": tenCommands,
      "src-tauri/src/scheme.rs": `fn reg(b: Builder) { b.register_uri_scheme_protocol("${SCHEME}", |_, _| {}) }`,
    },
    bad: { "src-tauri/commands.list": tenCommands, "src-tauri/src/scheme.rs": "fn reg() {}" },
  },
  P5: {
    ok: { "src-tauri/src/commands/plugins.rs": okBrokers },
    bad: { "src-tauri/src/commands/plugins.rs": okBrokers.replace("plugin_fs(token: String", "plugin_fs(id: String") },
  },
  P6: {
    ok: { [`${SHIM_ZONE}/loader.ts`]: 'import { invokePlugin } from "../ipc/plugins";\n// talks to @tauri-apps only via src/ipc' },
    bad: { [`${SHIM_ZONE}/loader.ts`]: 'import { invoke } from "@tauri-apps/api/core";' },
  },
  P7: {
    ok: {
      "src-tauri/Cargo.toml": "[features]\ndefault = []\nneg_plugin_skip_hash = []\n",
      "scripts/run-negative-controls.sh": "cargo test --features neg_plugin_skip_hash",
    },
    bad: { "src-tauri/Cargo.toml": '[features]\ndefault = ["neg_plugin_skip_hash"]\nneg_plugin_skip_hash = []\n' },
  },
};

/** Run every rule on its conforming + violating fixture; returns a list of problems (empty = good). */
export function selfTest() {
  const problems = [];
  for (const rule of RULES) {
    const fx = FIXTURES[rule.id];
    if (!fx) {
      problems.push(`${rule.id}: no fixture`);
      continue;
    }
    const okFindings = rule.check(memCtx(fx.ok)).filter((f) => f.status === "FAIL");
    const badFindings = rule.check(memCtx(fx.bad)).filter((f) => f.status === "FAIL");
    if (okFindings.length) problems.push(`${rule.id}: conforming fixture flagged: ${okFindings.map((f) => f.message).join("; ")}`);
    if (!badFindings.length) problems.push(`${rule.id}: violating fixture not caught`);
  }
  return problems;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv.includes("--self-test")) {
    const problems = selfTest();
    for (const p of problems) console.log(`SELFTEST ${p}`);
    console.log(problems.length ? `audit-plugin-gate self-test: ${problems.length} problem(s)` : "audit-plugin-gate self-test: OK");
    process.exit(problems.length ? 1 : 0);
  }
  let bad = 0;
  for (const r of run()) {
    const status = r.findings.length === 0 ? "PASS" : "FAIL";
    console.log(`${status} ${r.id} ${r.description}`);
    for (const f of r.findings) console.log(`    ${f.message}`);
    if (status !== "PASS") bad++;
  }
  console.log(bad ? `audit-plugin-gate: ${bad} rule(s) FAILED` : `audit-plugin-gate: OK (all rules PASS)`);
  process.exit(bad ? 1 : 0);
}
