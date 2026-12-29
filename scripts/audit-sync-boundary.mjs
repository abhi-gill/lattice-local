// Static half of the Phase 3 sync/auth boundary gate (03-04, D-03; completed in 03-18).
// Modeled on audit-brain-isolation.mjs. CLI: prints PASS/FAIL per rule; exits non-zero on any FAIL.
// Every rule now targets real, landed crate code (S1-S7); there are no PENDING rules remaining.
//   node scripts/audit-sync-boundary.mjs              audit the repo
//   node scripts/audit-sync-boundary.mjs --self-test  run every rule on a conforming + a violating fixture
// A "file system" ctx is { read(rel) -> string|null, list(relDir) -> rel[] (recursive, files only) }.
//
// Rule completion (03-18): S2/S3/S4 moved PENDING->real once the Rust crates landed. Each was
// investigated against the real code (not papered over): S2's credential-read probe was narrowed to
// the keychain read API (`chunked::get` / `SecretStore::get` / `store.get`) with `#[cfg(test)]` code
// excluded — the sole production reader is auth/src/store.rs (the keychain-only token path, D-13);
// S3 scans production code only (the two `http://` literals in sync-core were test-harness localhost
// URLs, not hardcoded production endpoints — D-15 keeps config secret-free + endpoint-driven); S4
// asserts the sync client inherits `redirect::Policy::none()` VIA netpolicy::build_http_client and
// builds no bespoke reqwest client (the policy lives in brain-client netpolicy, D-01). S7 (W1) forbids
// any `neg_` feature inside a `default = [...]` set — the catastrophic plaintext controls
// (`neg_crypto_plaintext_fallback` / `neg_server_sees_plaintext`, D-07) must NEVER ship enabled.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const LIST = "src-tauri/commands.list";
const CAP = "src-tauri/capabilities/main.json";
const ISO = "dist-isolation/index.js";
const SYNC_CMD = "src-tauri/src/commands/sync.rs";
const AUTH_CMD = "src-tauri/src/commands/auth.rs";

/** Strip line comments so commentary cannot satisfy or trip a rule. */
const code = (t) => (t ?? "").replace(/^\s*\/\/.*$/gm, "");
const hasCode = (t) => t !== null && code(t).trim().length > 0;

/** Excise every `#[cfg(test)]`-annotated item (mod/fn) via brace matching, ignoring braces inside
 *  double-quoted string literals (so `format!("http://{addr}")` in a test does not confuse the
 *  counter). Test code legitimately reads the store directly and dials localhost fixtures, so the
 *  production-boundary rules (S2/S3/S4) must not see it. */
function stripCfgTest(src) {
  const s = src ?? "";
  let out = "";
  let i = 0;
  while (i < s.length) {
    const at = s.indexOf("#[cfg(test)]", i);
    if (at === -1) return out + s.slice(i);
    out += s.slice(i, at);
    let j = s.indexOf("{", at);
    if (j === -1) return out; // attribute with no following block — drop the tail
    let depth = 0;
    let inStr = false;
    for (; j < s.length; j++) {
      const c = s[j];
      if (inStr) {
        if (c === "\\") j++;
        else if (c === '"') inStr = false;
        continue;
      }
      if (c === '"') inStr = true;
      else if (c === "{") depth++;
      else if (c === "}" && --depth === 0) {
        j++;
        break;
      }
    }
    i = j;
  }
  return out;
}

/** Production view of a Rust source file: comments stripped, then `#[cfg(test)]` items excised. */
const prod = (t) => stripCfgTest(code(t));

const fail = (rule, message) => ({ rule, status: "FAIL", message });

function filesUnder(ctx, dirs, ext) {
  return dirs.flatMap((d) => ctx.list(d)).filter((f) => ext.some((e) => f.endsWith(e)));
}

/** Secret-shaped substrings forbidden in any sync_/auth_ command or permission NAME (D-13). */
const SECRET_SHAPED = /(token|secret|password|passphrase)/i;

/** The EXPLICIT sync/auth credential-reader allowlist (D-03/D-13). A keychain credential read
 *  (`chunked::get` / `SecretStore::get` / `store.get`) may appear ONLY in these files, and only in
 *  production code (`#[cfg(test)]` reads are excised before the scan). The sole production reader is
 *  the keychain-only token store: auth/src/store.rs reassembles the chunked token via `chunked::get`
 *  (AUTH-04, D-13). auth/src/oidc.rs + account.rs only WRITE (TokenStore::save) and sync-crypto takes
 *  keys by value — none of them read the keychain. Extending this list is a deliberate, reviewed
 *  change (a new keychain reader is a boundary expansion). */
export const SYNC_CREDENTIAL_READERS = Object.freeze([
  "src-tauri/crates/auth/src/store.rs",
]);

/** Files that look like the sync HTTP client / provider endpoint config (target of S3/S4). */
const syncClientFiles = (ctx) =>
  filesUnder(ctx, ["src-tauri/crates/sync-core/src"], [".rs"]).filter((f) =>
    /reqwest::Client|build_http_client|SyncClient/.test(code(ctx.read(f))),
  );

export const RULES = [
  {
    id: "S1",
    description: "no sync_/auth_ command or permission name contains token/secret/password/passphrase",
    check(ctx) {
      const out = [];
      for (const line of (ctx.read(LIST) ?? "").split("\n").map((l) => l.trim())) {
        if (/^(sync|auth)_/.test(line) && SECRET_SHAPED.test(line)) out.push(fail("S1", `commands.list: secret-shaped command name "${line}"`));
      }
      for (const m of (ctx.read(CAP) ?? "").matchAll(/"(allow-(?:sync|auth)-[\w-]+)"/g)) {
        if (SECRET_SHAPED.test(m[1])) out.push(fail("S1", `capabilities: secret-shaped permission "${m[1]}"`));
      }
      for (const f of [SYNC_CMD, AUTH_CMD]) {
        for (const m of code(ctx.read(f)).matchAll(/fn\s+((?:sync|auth)_\w+)/g)) {
          if (SECRET_SHAPED.test(m[1])) out.push(fail("S1", `${f}: secret-shaped command fn "${m[1]}"`));
        }
      }
      if (!hasCode(ctx.read(LIST))) return [fail("S1", "commands.list missing")];
      return out;
    },
  },
  {
    id: "S2",
    description: "keychain credential reads (chunked::get / SecretStore::get / store.get) only in the sync/auth credential-reader allowlist (test code excluded)",
    check(ctx) {
      const scanned = filesUnder(ctx, ["src-tauri/crates/auth/src", "src-tauri/crates/sync-crypto/src", "src-tauri/crates/sync-core/src"], [".rs"]);
      // A keychain credential read: the chunked token path, the raw trait method, or a `store.get(`
      // on a SecretStore binding (conventionally named `store`). Narrow on purpose so reqwest
      // `.get(&url)` and HashMap `map.get(&k)` are NOT mistaken for credential access.
      const CRED_READ = /\bchunked::get\s*\(|\bSecretStore::get\b|\bstore\.get\s*\(/;
      const readers = scanned.filter((f) => CRED_READ.test(prod(ctx.read(f))));
      if (!readers.length) return [fail("S2", "no sync/auth keychain credential reader found — the keychain-only token read path must exist in the allowlist")];
      const allowed = new Set(SYNC_CREDENTIAL_READERS);
      return readers.filter((f) => !allowed.has(f)).map((f) => fail("S2", `${f}: keychain credential read outside the sync/auth allowlist`));
    },
  },
  {
    id: "S3",
    description: "no hardcoded sync endpoint / OIDC issuer URL literal in the sync client production code (D-15; endpoints come from secret-free config, preset issuer URLs are editable defaults D-10)",
    check(ctx) {
      const clients = syncClientFiles(ctx);
      if (!clients.length) return [fail("S3", "no sync client / provider file found — expected the config-driven provider factory")];
      const out = [];
      for (const f of clients) {
        for (const m of prod(ctx.read(f)).matchAll(/"https?:\/\/[^"]+"/g)) out.push(fail("S3", `${f}: hardcoded endpoint literal ${m[0]}`));
      }
      return out;
    },
  },
  {
    id: "S4",
    description: "the sync client inherits redirect::Policy::none() via netpolicy::build_http_client and builds no bespoke reqwest client (SSRF/redirect hardening, D-01)",
    check(ctx) {
      const clients = syncClientFiles(ctx);
      if (!clients.length) return [fail("S4", "no sync client / provider file found")];
      const out = [];
      // (a) netpolicy — the single hardened client builder — must itself pin Policy::none().
      const netpolicy = prod(ctx.read("src-tauri/crates/brain-client/src/netpolicy.rs") ?? "");
      if (!/redirect::Policy::none\(\)/.test(netpolicy)) out.push(fail("S4", "netpolicy::build_http_client no longer pins redirect::Policy::none()"));
      // (b) every sync client obtains its client through build_http_client; (c) none hand-rolls a
      // bespoke reqwest client or its own redirect policy (which would bypass the SSRF/DNS-pin guard).
      let usesNetpolicy = false;
      for (const f of clients) {
        const t = prod(ctx.read(f));
        if (/\bbuild_http_client\s*\(/.test(t)) usesNetpolicy = true;
        if (/reqwest::Client::builder\s*\(|ClientBuilder::new\s*\(|\.redirect\s*\(/.test(t)) out.push(fail("S4", `${f}: bespoke reqwest client / redirect policy bypasses netpolicy::build_http_client`));
      }
      if (!usesNetpolicy) out.push(fail("S4", "no sync client obtains its HTTP client via netpolicy::build_http_client"));
      return out;
    },
  },
  {
    id: "S5",
    description: "ACL agreement for sync_/auth_: commands.list == isolation ALLOWED == allow-* (kebab), no drift",
    check(ctx) {
      const list = ctx.read(LIST), iso = ctx.read(ISO), cap = ctx.read(CAP);
      if (!hasCode(list) || !hasCode(iso) || !hasCode(cap)) return [fail("S5", "an ACL file (commands.list / dist-isolation / capabilities) is missing")];
      const fromList = new Set(list.split("\n").map((l) => l.trim()).filter((l) => /^(sync|auth)_\w+$/.test(l)));
      const fromIso = new Set([...iso.matchAll(/"((?:sync|auth)_\w+)"/g)].map((m) => m[1]));
      const fromCap = new Set([...cap.matchAll(/"allow-((?:sync|auth)-[\w-]+)"/g)].map((m) => m[1].replace(/-/g, "_")));
      const out = [];
      const diff = (a, b, an, bn) => [...a].filter((x) => !b.has(x)).forEach((x) => out.push(fail("S5", `${x} is in ${an} but not ${bn}`)));
      diff(fromList, fromIso, "commands.list", "isolation ALLOWED");
      diff(fromIso, fromList, "isolation ALLOWED", "commands.list");
      diff(fromList, fromCap, "commands.list", "capabilities");
      diff(fromCap, fromList, "capabilities", "commands.list");
      if (fromList.size === 0) out.push(fail("S5", "no sync_/auth_ command is registered"));
      return out;
    },
  },
  {
    id: "S6",
    description: "no sync_/auth_ command returns a secret-shaped type (TokenBundle/Vdk/SecretString); RecoveryKit only from sync_e2e_enable",
    check(ctx) {
      const out = [];
      let saw = false;
      for (const f of [SYNC_CMD, AUTH_CMD]) {
        const t = code(ctx.read(f));
        if (!t.trim()) continue;
        saw = true;
        const re = /#\[tauri::command\][\s\S]*?fn\s+((?:sync|auth)_\w+)\s*\([\s\S]*?\)\s*->\s*([^{]*)\{/g;
        for (const m of t.matchAll(re)) {
          const [, name, ret] = m;
          if (/\b(TokenBundle|Vdk|SecretString)\b/.test(ret)) out.push(fail("S6", `${name} returns a secret-shaped type`));
          if (/\bRecoveryKit\b/.test(ret) && name !== "sync_e2e_enable") out.push(fail("S6", `${name} returns RecoveryKit (only sync_e2e_enable may, D-08)`));
        }
      }
      if (!saw) return [fail("S6", "commands/sync.rs and commands/auth.rs are both missing")];
      return out;
    },
  },
  {
    id: "S7",
    description: "no neg_ cargo feature inside a default = [...] set of any src-tauri Cargo.toml (catastrophic plaintext controls must never ship enabled, D-07/W1)",
    check(ctx) {
      const out = [];
      const tomls = ctx.list("src-tauri").filter((f) => f.endsWith("Cargo.toml"));
      if (!tomls.length) return [fail("S7", "no src-tauri Cargo.toml found")];
      for (const f of tomls) {
        const t = ctx.read(f);
        if (!t || !t.includes("neg_")) continue;
        for (const m of t.matchAll(/^\s*default\s*=\s*\[([^\]]*)\]/gm)) {
          if (/neg_/.test(m[1])) out.push(fail("S7", `${f}: neg_ feature inside a default = [...] list (would ship a negative control enabled)`));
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

/** One conforming and one violating in-memory fixture per rule (PENDING rules get their target so
 *  the real logic is exercised, never left as PENDING inside the self-test). */
export const FIXTURES = {
  S1: {
    ok: { [LIST]: "sync_status\nauth_account_login", [CAP]: '"allow-sync-status"', [SYNC_CMD]: "pub async fn sync_status() {}" },
    bad: { [LIST]: "sync_get_token\nauth_status", [CAP]: '"allow-auth-password-set"' },
  },
  S2: {
    // The allowlisted reader (store.rs) reading via chunked::get is clean; a test-only store.get in
    // the same file must NOT count (it is excised). A chunked::get in any other file is a violation.
    ok: { "src-tauri/crates/auth/src/store.rs": "fn load(&self){ chunked::get(self.store.as_ref(), &self.key); }\n#[cfg(test)]\nmod t { fn x(s:&dyn SecretStore){ store.get(&k); } }" },
    bad: { "src-tauri/crates/sync-core/src/provider.rs": "fn f(){ chunked::get(store, &k); }" },
  },
  S3: {
    // A config-driven client with a localhost fixture URL confined to #[cfg(test)] is clean; a
    // hardcoded production endpoint literal is a violation.
    ok: { "src-tauri/crates/sync-core/src/client.rs": 'fn real(ap:bool){ build_http_client(ap); }\n#[cfg(test)]\nmod t { fn x(){ let u = "http://127.0.0.1:0"; } }' },
    bad: { "src-tauri/crates/sync-core/src/client.rs": 'fn real(ap:bool){ build_http_client(ap); let u = "https://sync.example/v1"; }' },
  },
  S4: {
    ok: {
      "src-tauri/crates/brain-client/src/netpolicy.rs": "pub fn build_http_client(p:bool){ b.redirect(reqwest::redirect::Policy::none()); }",
      "src-tauri/crates/sync-core/src/client.rs": "fn real(ap:bool){ let c = build_http_client(ap); }",
    },
    bad: {
      "src-tauri/crates/brain-client/src/netpolicy.rs": "pub fn build_http_client(p:bool){ b.redirect(reqwest::redirect::Policy::none()); }",
      "src-tauri/crates/sync-core/src/client.rs": "fn real(){ let c = reqwest::Client::builder().build(); }",
    },
  },
  S7: {
    ok: { "src-tauri/crates/sync-core/Cargo.toml": "[features]\ndefault = []\nneg_sync_last_writer_wins = []\n" },
    bad: { "src-tauri/Cargo.toml": '[features]\ndefault = ["neg_server_sees_plaintext"]\nneg_server_sees_plaintext = []\n' },
  },
  S5: {
    ok: { [LIST]: "sync_status\nauth_status", [ISO]: 'var ALLOWED=["sync_status","auth_status"]', [CAP]: '"allow-sync-status","allow-auth-status"' },
    bad: { [LIST]: "sync_status\nauth_status", [ISO]: 'var ALLOWED=["sync_status"]', [CAP]: '"allow-sync-status","allow-auth-status"' },
  },
  S6: {
    ok: { [SYNC_CMD]: "#[tauri::command]\npub async fn sync_e2e_enable() -> Result<RecoveryKit, AppError> { x }\n#[tauri::command]\npub async fn sync_status() -> Result<SyncStatus, AppError> { y }", [AUTH_CMD]: "#[tauri::command]\npub async fn auth_status() -> Result<AuthStatus, AppError> { z }" },
    bad: { [SYNC_CMD]: "#[tauri::command]\npub async fn sync_now() -> Result<TokenBundle, AppError> { x }", [AUTH_CMD]: "#[tauri::command]\npub async fn auth_status() -> Result<RecoveryKit, AppError> { z }" },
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
    const ok = rule.check(memCtx(fx.ok)).filter((f) => f.status === "FAIL" || f.status === "PENDING");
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
    console.log(problems.length ? "audit-sync-boundary self-test FAILED" : `audit-sync-boundary self-test ok (${RULES.length} rules)`);
    process.exit(problems.length ? 1 : 0);
  }
  let bad = 0;
  for (const r of run()) {
    const status = r.findings.length === 0 ? "PASS" : r.findings.every((f) => f.status === "PENDING") ? "PENDING" : "FAIL";
    console.log(`${status} ${r.id} ${r.description}`);
    for (const f of r.findings) console.log(`    ${f.message}`);
    if (status !== "PASS") bad++;
  }
  process.exit(bad ? 1 : 0);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
