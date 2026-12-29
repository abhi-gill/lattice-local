// Static half of the Phase 4 isolation gate (T-ISO-14, BRAIN-11): rules R1-R12 (skeleton 04-04,
// completed in 04-26). CLI: prints PASS/FAIL per rule, exits non-zero on any finding. A rule whose
// target file is missing FAILS (there is no PENDING state any more).
//   node scripts/audit-brain-isolation.mjs              audit the repo
//   node scripts/audit-brain-isolation.mjs --self-test  run every rule on a conforming and a violating fixture
// A "file system" ctx is { read(rel) -> string|null, list(relDir) -> rel[] (recursive, files only) }.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const BC = "src-tauri/crates/brain-client/src";
const CMD = "src-tauri/src/commands/brain.rs";
const WRAP = "src/ipc/brain.ts";

/** Strip line comments so commentary cannot satisfy or trip a rule. */
const code = (t) => (t ?? "").replace(/^\s*\/\/.*$/gm, "");
const hasCode = (t) => t !== null && code(t).trim().length > 0;
const missing = (rule, why) => fail(rule, `missing target: ${why}`);

/** Removes every item/statement guarded by `#[cfg(feature = "neg_...")]` (the negative-control
 *  mutations, plan 04-26). The attribute and the single statement or block that follows are dropped. */
export function stripNeg(t) {
  const re = /#\[cfg\(feature\s*=\s*"neg_\w+"\)\]/g;
  let out = "";
  let last = 0;
  let m;
  while ((m = re.exec(t)) !== null) {
    if (m.index < last) continue;
    out += t.slice(last, m.index);
    let i = m.index + m[0].length;
    let depth = 0;
    let started = false;
    for (; i < t.length; i++) {
      const c = t[i];
      if ("{([".includes(c)) {
        depth++;
        started = true;
      } else if ("})]".includes(c)) {
        depth--;
        if (depth <= 0 && c === "}") {
          i++;
          const rest = t.slice(i).match(/^\s*;/);
          if (rest) i += rest[0].length;
          break;
        }
      } else if (c === ";" && depth === 0) {
        i++;
        break;
      }
    }
    void started;
    last = i;
    re.lastIndex = i;
  }
  return out + t.slice(last);
}
/** Production view of a source file: comments and negative-control blocks removed. */
const prod = (t) => stripNeg(code(t));
const fail = (rule, message) => ({ rule, status: "FAIL", message });

function filesUnder(ctx, dirs, ext) {
  return dirs.flatMap((d) => ctx.list(d)).filter((f) => ext.some((e) => f.endsWith(e)));
}

/** The EXPLICIT credential-reader allowlist (D-03, D-09, plan 04-25): exactly these two files. A third
 *  reader fails R1; extending this list is a deliberate, reviewed change (see tests/sole_reader.rs). */
export const CREDENTIAL_READERS = Object.freeze([`${BC}/auth.rs`, `${BC}/oauth.rs`]);

export const RULES = [
  {
    id: "R1",
    description: "credential reads (SecretStore::get / .get(&) only in brain-client auth.rs and oauth.rs",
    check(ctx) {
      const allowed = new Set(CREDENTIAL_READERS);
      // Phase 0 secrets commands legitimately read for redaction; scope to brain code only.
      const files = filesUnder(ctx, [BC, "src-tauri/src"], [".rs"]).filter((f) => f.startsWith(BC) || /\/brain[\w]*\.rs$/.test(f));
      const out = files
        .filter((f) => !allowed.has(f))
        .filter((f) => /SecretStore::get|\.get\(&/.test(code(ctx.read(f))) && /SecretStore|secrets::/.test(code(ctx.read(f))))
        .map((f) => fail("R1", `${f}: credential read outside auth.rs/oauth.rs`));
      if (!out.length && !hasCode(ctx.read(`${BC}/auth.rs`))) return [missing("R1", "brain-client auth.rs")];
      return out;
    },
  },
  {
    id: "R2",
    description: "no active_brain|current_brain|static mut|lazy_static|OnceCell holding a brain in src-tauri/src or brain-client/src",
    check(ctx) {
      const re = /active_brain|current_brain|static\s+mut|lazy_static|OnceCell/;
      return filesUnder(ctx, ["src-tauri/src", BC], [".rs"])
        .filter((f) => re.test(prod(ctx.read(f))))
        .map((f) => fail("R2", `${f}: global/active brain state`));
    },
  },
  {
    id: "R3",
    description: "every pub (async) fn brain_* in commands/brain.rs that touches the manager takes brain_id/brain_ids",
    check(ctx) {
      const t = ctx.read(CMD);
      if (!hasCode(t)) return [missing("R3", "commands/brain.rs")];
      const exempt = new Set(["brain_preset_list", "brain_list", "brain_add", "brain_search_cancel"]);
      const out = [];
      const re = /pub\s+(?:async\s+)?fn\s+(brain_\w+)\s*(?:<[^>]*>)?\s*\(([\s\S]*?)\)\s*(?:->[^{]*)?\{([\s\S]*?)\n\}/g;
      for (const m of prod(t).matchAll(re)) {
        const [, name, params, body] = m;
        if (exempt.has(name)) continue;
        if (!/manager|BrainManager|brains\b|State</.test(params + body)) continue;
        if (!/brain_id|brain_ids/.test(params)) out.push(fail("R3", `${name}: touches the manager without a brain_id/brain_ids parameter`));
      }
      return out;
    },
  },
  {
    id: "R4",
    description: "redirect::Policy::none() present in brain-client transport.rs",
    check(ctx) {
      const t = ctx.read(`${BC}/transport.rs`);
      if (!hasCode(t)) return [missing("R4", "brain-client transport.rs")];
      return /redirect::Policy::none\(\)/.test(code(t)) ? [] : [fail("R4", "transport.rs lacks redirect::Policy::none()")];
    },
  },
  {
    id: "R5",
    description: "no default_headers call anywhere in brain-client/src",
    check(ctx) {
      return filesUnder(ctx, [BC], [".rs"])
        .filter((f) => /default_headers\s*\(/.test(code(ctx.read(f))))
        .map((f) => fail("R5", `${f}: default_headers (shared header could carry a credential across brains)`));
    },
  },
  {
    id: "R6",
    description: "no {@html} / innerHTML in src/views/brain",
    check(ctx) {
      const files = filesUnder(ctx, ["src/views/brain"], [".svelte", ".ts"]);
      if (!files.length) return [missing("R6", "src/views/brain")];
      return files.filter((f) => /\{@html|innerHTML/.test(ctx.read(f) ?? "")).map((f) => fail("R6", `${f}: raw HTML sink in brain UI`));
    },
  },
  {
    id: "R7",
    description: 'no command name or permission containing "token"',
    check(ctx) {
      const files = [CMD, WRAP, ...ctx.list("src-tauri/permissions"), ...ctx.list("src-tauri/capabilities")];
      const out = [];
      for (const f of files) {
        const t = ctx.read(f);
        if (!t) continue;
        for (const m of code(t).matchAll(/\b(?:fn|command|permission|identifier)\b[^\n]*?\b(brain\w*token\w*|\w*token\w*brain\w*)\b/gi)) {
          out.push(fail("R7", `${f}: token-like command/permission name "${m[1]}"`));
        }
        if (/allow-brain-[\w-]*token|"brain_[\w]*token/i.test(t)) out.push(fail("R7", `${f}: token-like permission/command`));
      }
      return out;
    },
  },
  {
    id: "R8",
    description: "Remember wrapper in src/ipc/brain.ts takes a single string brain id",
    check(ctx) {
      const t = ctx.read(WRAP);
      if (!hasCode(t)) return [missing("R8", "src/ipc/brain.ts")];
      const m = code(t).match(/export\s+(?:async\s+)?function\s+brainRemember\s*\(([^)]*)\)|export\s+const\s+brainRemember\s*=\s*(?:async\s*)?\(([^)]*)\)/);
      if (!m) return [missing("R8", "brainRemember wrapper")];
      const params = (m[1] ?? m[2]).split(",")[0] ?? "";
      return /:\s*string\s*$/.test(params.trim()) && !/\[\]|Array|\|/.test(params)
        ? []
        : [fail("R8", `brainRemember first parameter must be a single string brain id, got "${params.trim()}"`)];
    },
  },
  {
    id: "R9",
    description: "no neg_* feature in any default feature set, tauri.conf.json, verify scripts, package scripts or release workflow",
    check(ctx) {
      const out = [];
      const all = ["src-tauri", ".github", "scripts", "package.json"].flatMap((d) => (d === "package.json" ? [d] : ctx.list(d)));
      for (const f of all) {
        const t = ctx.read(f);
        if (!t || !t.includes("neg_")) continue;
        const base = f.split("/").pop();
        if (base === "Cargo.toml") {
          for (const m of t.matchAll(/^\s*default\s*=\s*\[([^\]]*)\]/gm)) {
            if (m[1].includes("neg_")) out.push(fail("R9", `${f}: neg_ feature inside a default = [...] list`));
          }
        } else if (base === "tauri.conf.json" || /^tauri\.[\w.-]*conf\.json$/.test(base)) {
          out.push(fail("R9", `${f}: neg_ feature referenced from bundle config`));
        } else if (/^verify-[\w-]*\.sh$/.test(base)) {
          out.push(fail("R9", `${f}: neg_ feature referenced from a verify script (only run-negative-controls.sh may build them)`));
        } else if (/^release[\w.-]*\.ya?ml$/.test(base)) {
          out.push(fail("R9", `${f}: neg_ feature referenced from a release workflow`));
        } else if (/\.ya?ml$/.test(f) || base === "package.json") {
          t.split("\n").forEach((line, i) => {
            if (line.includes("neg_") && /--release|tauri\s+build|bundle/.test(line)) out.push(fail("R9", `${f}:${i + 1}: neg_ feature on a release/bundle build line`));
          });
        }
      }
      if (!ctx.list("src-tauri").some((f) => f.endsWith("Cargo.toml"))) out.push(missing("R9", "src-tauri Cargo.toml files"));
      return out;
    },
  },
  {
    id: "R10",
    description: 'rmcp dependencies set default-features = false and never enable a "server" feature',
    check(ctx) {
      const out = [];
      const tomls = ctx.list("src-tauri").filter((f) => f.endsWith("Cargo.toml"));
      let seen = 0;
      for (const f of tomls) {
        (ctx.read(f) ?? "").split("\n").forEach((line, i) => {
          if (!/^\s*rmcp\s*=/.test(line)) return;
          seen++;
          if (!/default-features\s*=\s*false/.test(line)) out.push(fail("R10", `${f}:${i + 1}: rmcp without default-features = false`));
          if (/"(?:server|transport-streamable-http-server[\w-]*|transport-sse-server)"/.test(line)) out.push(fail("R10", `${f}:${i + 1}: rmcp server feature enabled`));
        });
      }
      if (!seen) out.push(missing("R10", "an rmcp dependency line"));
      return out;
    },
  },
  {
    id: "R11",
    description: "Policy::none() in transport.rs and no Policy::limited / Policy::default in brain-client/src outside neg_ blocks",
    check(ctx) {
      const out = [];
      const t = ctx.read(`${BC}/transport.rs`);
      if (!hasCode(t)) return [missing("R11", "brain-client transport.rs")];
      if (!/Policy::none\(\)/.test(prod(t))) out.push(fail("R11", "transport.rs lacks Policy::none()"));
      for (const f of filesUnder(ctx, [BC], [".rs"])) {
        if (/Policy::(?:limited|default)\b/.test(prod(ctx.read(f)))) out.push(fail("R11", `${f}: redirect policy that follows redirects`));
      }
      return out;
    },
  },
  {
    id: "R12",
    description: "no tracing macro in brain-client/src or brain_state.rs interpolates query/text/body/token/credential/secret",
    check(ctx) {
      const out = [];
      const files = [...filesUnder(ctx, [BC], [".rs"]), "src-tauri/src/brain_state.rs"];
      const word = /\b(?:query|text|body|token|credential|secret|bearer)\b/;
      for (const f of files) {
        const t = ctx.read(f);
        if (!t) continue;
        const src = prod(t);
        for (const m of src.matchAll(/tracing::(?:trace|debug|info|warn|error)!\s*\(/g)) {
          let depth = 1;
          let i = m.index + m[0].length;
          const start = i;
          let inStr = false;
          for (; i < src.length && depth > 0; i++) {
            const c = src[i];
            if (inStr) {
              if (c === "\\") i++;
              else if (c === '"') inStr = false;
            } else if (c === '"') inStr = true;
            else if (c === "(") depth++;
            else if (c === ")") depth--;
          }
          const args = src.slice(start, i - 1);
          const outside = args.replace(/"(?:\\.|[^"\\])*"/g, '""');
          const placeholders = [...args.matchAll(/\{([^}:]*)(?::[^}]*)?\}/g)].map((p) => p[1]);
          const hit = word.test(outside) || placeholders.some((p) => word.test(p));
          if (hit) out.push(fail("R12", `${f}: tracing macro interpolates a sensitive variable: ${args.trim().slice(0, 60)}`));
        }
      }
      return out;
    },
  },
];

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

export function memCtx(files) {
  return {
    read: (rel) => (rel in files ? files[rel] : null),
    list: (rel) => Object.keys(files).filter((f) => f.startsWith(rel.endsWith("/") ? rel : `${rel}/`)),
  };
}

/** Findings for every rule against a repo root. */
export function run(root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..")) {
  const ctx = diskCtx(root);
  return RULES.map((r) => ({ id: r.id, description: r.description, findings: r.check(ctx) }));
}

/** One conforming and one violating in-memory fixture per rule. */
export const FIXTURES = {
  R1: {
    ok: {
      [`${BC}/auth.rs`]: "fn a(s:&SecretStore){ s.get(&k); }",
      [`${BC}/oauth.rs`]: "use secrets::SecretStore;\nfn o(s:&SecretStore){ s.get(&k); }",
      [`${BC}/session.rs`]: "fn s(){}",
    },
    bad: { [`${BC}/auth.rs`]: "fn a(){}", [`${BC}/session.rs`]: "use secrets::SecretStore;\nfn s(s:&SecretStore){ s.get(&k); }" },
  },
  R2: {
    ok: { [`${BC}/session.rs`]: "struct Rt { brains: HashMap<BrainId, Runtime> }" },
    bad: { "src-tauri/src/state.rs": "static mut active_brain: Option<String> = None;" },
  },
  R3: {
    ok: { [CMD]: "pub async fn brain_page_get(manager: State<BrainManager>, brain_id: String) -> R {\n  x\n}\npub fn brain_list(m: State<BrainManager>) -> R {\n  y\n}\n" },
    bad: { [CMD]: "pub async fn brain_ping(manager: State<BrainManager>) -> R {\n  x\n}\n" },
  },
  R4: {
    ok: { [`${BC}/transport.rs`]: "let c = Client::builder().redirect(reqwest::redirect::Policy::none());" },
    bad: { [`${BC}/transport.rs`]: "let c = Client::builder().build();" },
  },
  R5: {
    ok: { [`${BC}/transport.rs`]: "let c = Client::builder().build();" },
    bad: { [`${BC}/transport.rs`]: "let c = Client::builder().default_headers(h).build();" },
  },
  R6: {
    ok: { "src/views/brain/Panel.svelte": "<p>{text}</p>" },
    bad: { "src/views/brain/Panel.svelte": "<div>{@html body}</div>" },
  },
  R7: {
    ok: { [CMD]: "pub async fn brain_set_credential(brain_id: String) {}" },
    bad: { [CMD]: "pub async fn brain_get_token(brain_id: String) {}" },
  },
  R8: {
    ok: { [WRAP]: "export async function brainRemember(brainId: string, text: string) {}" },
    bad: { [WRAP]: "export async function brainRemember(brainIds: string[], text: string) {}" },
  },
  R9: {
    ok: {
      "src-tauri/Cargo.toml": '[features]\ndefault = []\nneg_shared_header = []\n',
      "src-tauri/tauri.conf.json": '{"bundle":{"active":true}}',
      "scripts/run-negative-controls.sh": "cargo test --features neg_shared_header",
    },
    bad: { "src-tauri/Cargo.toml": '[features]\ndefault = ["neg_log_secret"]\nneg_log_secret = []\n' },
  },
  R10: {
    ok: { "src-tauri/crates/brain-client/Cargo.toml": 'rmcp = { version = "=3.7.0", default-features = false, features = ["client", "auth"] }' },
    bad: { "src-tauri/crates/brain-client/Cargo.toml": 'rmcp = { version = "=3.7.0", features = ["client", "server"] }' },
  },
  R11: {
    ok: {
      [`${BC}/transport.rs`]:
        '#[cfg(feature = "neg_follow_redirect")]\nlet policy = Policy::limited(5);\n#[cfg(not(feature = "neg_follow_redirect"))]\nlet policy = Policy::none();',
    },
    bad: { [`${BC}/transport.rs`]: "let policy = Policy::none();\nlet other = Policy::limited(3);" },
  },
  R12: {
    ok: {
      [`${BC}/session.rs`]: 'tracing::info!(brain = %id, "connected");\n#[cfg(feature = "neg_log_secret")]\ntracing::warn!("auth {}", token);',
    },
    bad: { [`${BC}/session.rs`]: 'tracing::warn!("search failed for {}", query);' },
  },
};

export function selfTest() {
  const problems = [];
  for (const rule of RULES) {
    const fx = FIXTURES[rule.id];
    if (!fx) {
      problems.push(`${rule.id}: no fixtures`);
      continue;
    }
    const ok = rule.check(memCtx(fx.ok)).filter((f) => f.status === "FAIL");
    const bad = rule.check(memCtx(fx.bad)).filter((f) => f.status === "FAIL");
    if (ok.length) problems.push(`${rule.id}: conforming fixture flagged: ${ok[0].message}`);
    if (!bad.length) problems.push(`${rule.id}: violating fixture not flagged`);
  }
  return problems;
}

function main() {
  if (process.argv.includes("--self-test")) {
    const problems = selfTest();
    for (const p of problems) console.error(`SELF-TEST FAIL ${p}`);
    console.log(problems.length ? "audit-brain-isolation self-test FAILED" : `audit-brain-isolation self-test ok (${RULES.length} rules)`);
    process.exit(problems.length ? 1 : 0);
  }
  let bad = 0;
  for (const r of run()) {
    const status = r.findings.length === 0 ? "PASS" : "FAIL";
    console.log(`${status} ${r.id} ${r.description}`);
    for (const f of r.findings) console.log(`    ${f.message}`);
    if (status !== "PASS") bad++;
  }
  process.exit(bad ? 1 : 0);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
