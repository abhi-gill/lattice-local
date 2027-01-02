// Static privilege-boundary audit (D-07, D-04, DIST-03).
// audit(root) -> string[] of violations. CLI: exits 1 when any violation is found.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const FORBIDDEN_PREFIXES = ["fs:", "shell:", "http:", "opener:", "updater:", "process:", "dialog:"];
const EVENT_PERMS = ["core:event:allow-listen", "core:event:allow-unlisten"];
const EVENT_PLUGIN_CMDS = ["plugin:event|listen", "plugin:event|unlisten"];
const SECRET_GETTER = /secret_get|get_secret|read_secret|token/i;
const EXPECTED_CONNECT_SRC = "ipc: http://ipc.localhost";

const BANNED_NPM = [
  "@tauri-apps/plugin-fs",
  "@tauri-apps/plugin-shell",
  "@tauri-apps/plugin-opener",
  "@tauri-apps/plugin-updater",
  "tauri-specta",
  "ts-rs",
];
// tauri-plugin-updater (Rust) is required by plan 09 and intentionally NOT banned.
const BANNED_CRATES = [
  "tauri-plugin-fs",
  "tauri-plugin-shell",
  "tauri-plugin-opener",
  "tauri-specta",
  "ts-rs",
];

const kebab = (s) => s.replace(/_/g, "-");
const escapeRe = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

function readText(p) {
  return fs.existsSync(p) ? fs.readFileSync(p, "utf8") : null;
}

function readJson(p, out, label) {
  const t = readText(p);
  if (t === null) {
    out.push(`${label}: file missing`);
    return null;
  }
  try {
    return JSON.parse(t);
  } catch (e) {
    out.push(`${label}: invalid JSON (${e.message})`);
    return null;
  }
}

function findDangerous(node, trail, out) {
  if (node === null || typeof node !== "object") return;
  for (const [k, v] of Object.entries(node)) {
    if (k.toLowerCase().startsWith("dangerous")) out.push(`tauri.conf.json: forbidden key ${trail}.${k}`);
    findDangerous(v, `${trail}.${k}`, out);
  }
}

function parseCsp(csp) {
  if (typeof csp === "string") {
    const o = {};
    for (const d of csp.split(";")) {
      const parts = d.trim().split(/\s+/);
      if (parts[0]) o[parts[0]] = parts.slice(1).join(" ");
    }
    return o;
  }
  const o = {};
  for (const [k, v] of Object.entries(csp ?? {})) o[k] = Array.isArray(v) ? v.join(" ") : String(v);
  return o;
}

function cargoManifests(root) {
  const base = path.join(root, "src-tauri");
  const files = [path.join(base, "Cargo.toml")];
  const crates = path.join(base, "crates");
  if (fs.existsSync(crates)) {
    for (const d of fs.readdirSync(crates)) files.push(path.join(crates, d, "Cargo.toml"));
  }
  return files.filter((f) => fs.existsSync(f));
}

export function audit(root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..")) {
  const v = [];
  const tauriDir = path.join(root, "src-tauri");

  // --- commands.list ---
  const listText = readText(path.join(tauriDir, "commands.list"));
  const commands = (listText ?? "")
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l && !l.startsWith("#"));
  if (listText === null) v.push("commands.list: file missing");
  for (const c of commands) {
    if (SECRET_GETTER.test(c)) v.push(`commands.list: secret-getter-like command name "${c}"`);
  }

  // --- capabilities ---
  const allow = new Set(EVENT_PERMS);
  for (const c of commands) allow.add(`allow-${kebab(c)}`);
  const capDir = path.join(tauriDir, "capabilities");
  const granted = new Set();
  if (!fs.existsSync(capDir)) v.push("capabilities: directory missing");
  else {
    for (const f of fs.readdirSync(capDir).filter((n) => n.endsWith(".json"))) {
      const cap = readJson(path.join(capDir, f), v, `capabilities/${f}`);
      if (!cap) continue;
      if (cap.remote) v.push(`capabilities/${f}: remote capability grants are forbidden`);
      for (const p of cap.permissions ?? []) {
        const id = typeof p === "string" ? p : p?.identifier;
        if (typeof id !== "string") {
          v.push(`capabilities/${f}: unparseable permission entry`);
          continue;
        }
        granted.add(id);
        const prefix = FORBIDDEN_PREFIXES.find((x) => id.startsWith(x));
        if (prefix) {
          v.push(`capabilities/${f}: forbidden permission "${id}" (prefix ${prefix})`);
        } else if (/secret/i.test(id) && /get/i.test(id)) {
          v.push(`capabilities/${f}: forbidden secret-getter permission "${id}"`);
        } else if (!allow.has(id)) {
          v.push(`capabilities/${f}: permission "${id}" is not in the allowlist`);
        }
      }
    }
  }
  // both-direction command <-> capability
  for (const c of commands) {
    if (!granted.has(`allow-${kebab(c)}`)) v.push(`commands.list: "${c}" has no allow-${kebab(c)} capability permission`);
  }
  const cmdPerms = new Set(commands.map((c) => `allow-${kebab(c)}`));
  for (const g of granted) {
    if (g.startsWith("allow-") && !cmdPerms.has(g)) v.push(`capabilities: "${g}" has no matching command in commands.list`);
  }

  // --- tauri.conf.json ---
  const conf = readJson(path.join(tauriDir, "tauri.conf.json"), v, "tauri.conf.json");
  let isolation = false;
  if (conf) {
    const app = conf.app ?? {};
    if (app.withGlobalTauri === true) v.push("tauri.conf.json: withGlobalTauri must not be true");
    const sec = app.security ?? {};
    const csp = parseCsp(sec.csp);
    if (csp["connect-src"] !== EXPECTED_CONNECT_SRC) {
      v.push(`tauri.conf.json: connect-src must be exactly "${EXPECTED_CONNECT_SRC}" (got "${csp["connect-src"]}")`);
    }
    const script = csp["script-src"] ?? "";
    if (/(?<!wasm-)unsafe-eval/.test(script)) v.push("tauri.conf.json: script-src contains unsafe-eval");
    if (/https?:|wss?:|\*/.test(script)) v.push("tauri.conf.json: script-src contains a remote host");
    // Plugin loader delta (05-04, D-02): the ONLY script-src widening is the custom loader scheme.
    if (!/\blattice-plugin:/.test(script)) v.push("tauri.conf.json: script-src must include the lattice-plugin: loader scheme (05-04 delta)");
    // A3: the form-submit / top-level navigation exfiltration channel must be closed.
    const formAction = csp["form-action"] ?? "";
    if (formAction !== "'none'") v.push(`tauri.conf.json: form-action must be 'none' (got "${formAction}")`);
    findDangerous(sec, "app.security", v);
    findDangerous(conf.plugins, "plugins", v);
    const upd = conf.plugins?.updater;
    if (upd && Object.keys(upd).some((k) => k.toLowerCase() === "allowdowngrades")) {
      v.push("tauri.conf.json: plugins.updater.allowDowngrades is forbidden");
    }
    isolation = sec.pattern?.use === "isolation";
  }

  // --- isolation ALLOWED list ---
  if (isolation) {
    const hook = readText(path.join(root, "dist-isolation", "index.js"));
    if (hook === null) v.push("dist-isolation/index.js: missing while pattern isolation is on");
    else {
      const grab = (name) => {
        const m = hook.match(new RegExp(`var\\s+${name}\\s*=\\s*\\[([\\s\\S]*?)\\]`));
        return m ? [...m[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]) : null;
      };
      const allowed = grab("ALLOWED");
      const events = grab("EVENT_PLUGIN");
      const same = (a, b) => a.length === b.length && new Set(a).size === a.length && b.every((x) => a.includes(x));
      if (!allowed) v.push("dist-isolation/index.js: ALLOWED array not found");
      else if (!same(allowed, commands)) {
        v.push(`dist-isolation/index.js: ALLOWED [${allowed.join(",")}] != commands.list [${commands.join(",")}]`);
      }
      if (!events) v.push("dist-isolation/index.js: EVENT_PLUGIN array not found");
      else if (!same(events, EVENT_PLUGIN_CMDS)) {
        v.push(`dist-isolation/index.js: EVENT_PLUGIN [${events.join(",")}] != [${EVENT_PLUGIN_CMDS.join(",")}]`);
      }
    }
  }

  // --- forbidden packages (D-04) ---
  const pkg = readJson(path.join(root, "package.json"), v, "package.json");
  if (pkg) {
    for (const sec of ["dependencies", "devDependencies", "optionalDependencies", "peerDependencies"]) {
      for (const name of Object.keys(pkg[sec] ?? {})) {
        if (BANNED_NPM.includes(name)) v.push(`package.json: forbidden package "${name}" in ${sec}`);
      }
    }
  }
  for (const file of cargoManifests(root)) {
    const text = fs.readFileSync(file, "utf8");
    const rel = path.relative(root, file);
    for (const name of BANNED_CRATES) {
      const re = new RegExp(`^\\s*(?:\\[[^\\]]*\\.)?${escapeRe(name)}\\s*(?:=|\\.|\\])`, "m");
      if (re.test(text)) v.push(`${rel}: forbidden crate "${name}"`);
    }
  }

  return v;
}

const invoked = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (invoked) {
  const violations = audit();
  if (violations.length) {
    for (const x of violations) console.error(`VIOLATION: ${x}`);
    process.exit(1);
  }
  console.log("audit-capabilities: OK");
}
