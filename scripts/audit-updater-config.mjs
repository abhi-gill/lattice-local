// Production updater config audit. `node scripts/audit-updater-config.mjs`;
// Allows the updater to remain disabled (no plugins.updater block and createUpdaterArtifacts !== true).
// Whenever plugins.updater IS configured, enforces every downgrade-defense and HTTPS invariant.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(here, "..");

function readJson(file) {
  return JSON.parse(fs.readFileSync(file, "utf8"));
}

function minVersion(req) {
  const m = /(\d+)(?:\.(\d+))?(?:\.(\d+))?/.exec(req);
  return m ? [Number(m[1]), Number(m[2] ?? 0), Number(m[3] ?? 0)] : null;
}

function gte(a, b) {
  for (let i = 0; i < 3; i++) {
    if (a[i] !== b[i]) return a[i] > b[i];
  }
  return true;
}

export function audit(root = REPO, { release = false } = {}) {
  const v = [];
  const confPath = path.join(root, "src-tauri/tauri.conf.json");
  const conf = readJson(confPath);
  const u = conf.plugins?.updater;

  if (u) {
    if (u.requireSignedVersion !== true) v.push("updater: requireSignedVersion must be true");
    if ("allowDowngrades" in u) v.push("updater: allowDowngrades must not be present");
    for (const k of Object.keys(u)) {
      if (k.startsWith("dangerous")) v.push(`updater: forbidden key "${k}"`);
    }
    if (typeof u.pubkey !== "string" || u.pubkey.trim().length === 0) v.push("updater: pubkey is empty");
    if (!Array.isArray(u.endpoints) || u.endpoints.length === 0) {
      v.push("updater: endpoints missing");
    } else {
      for (const e of u.endpoints) {
        if (typeof e !== "string" || !e.startsWith("https://")) {
          v.push(`updater: endpoint "${e}" must use https://`);
        }
      }
    }
    if (conf.bundle?.createUpdaterArtifacts !== true) v.push("bundle.createUpdaterArtifacts must be true when updater is configured");
    if (release) {
      const devFile = path.join(root, "scripts/dev-pubkey.txt");
      if (fs.existsSync(devFile)) {
        const dev = fs.readFileSync(devFile, "utf8").trim();
        if (dev && u.pubkey?.trim() === dev) {
          v.push("updater: pubkey is the committed dev pubkey; production key required");
        }
      }
    }
  } else if (conf.bundle?.createUpdaterArtifacts === true) {
    v.push("bundle.createUpdaterArtifacts is true but plugins.updater is missing");
  }

  // No JS updater plugin.
  const pkgPath = path.join(root, "package.json");
  if (fs.existsSync(pkgPath)) {
    const pkg = readJson(pkgPath);
    for (const sec of ["dependencies", "devDependencies", "optionalDependencies", "peerDependencies"]) {
      if (pkg[sec] && "@tauri-apps/plugin-updater" in pkg[sec]) {
        v.push(`package.json: forbidden @tauri-apps/plugin-updater in ${sec}`);
      }
    }
  }

  // No updater:* permission in any capability.
  const capDir = path.join(root, "src-tauri/capabilities");
  if (fs.existsSync(capDir)) {
    for (const f of fs.readdirSync(capDir).filter((n) => n.endsWith(".json"))) {
      const cap = readJson(path.join(capDir, f));
      for (const p of cap.permissions ?? []) {
        const id = typeof p === "string" ? p : p?.identifier;
        if (typeof id === "string" && id.startsWith("updater:")) {
          v.push(`capabilities/${f}: forbidden permission "${id}"`);
        }
      }
    }
  }

  // Layer 1: plugin >= 2.12.0.
  const cargo = fs.readFileSync(path.join(root, "src-tauri/Cargo.toml"), "utf8");
  const m = /^\s*tauri-plugin-updater\s*=\s*(?:"([^"]+)"|\{[^}]*version\s*=\s*"([^"]+)"[^}]*\})/m.exec(cargo);
  if (!m) {
    v.push("Cargo.toml: tauri-plugin-updater dependency not found");
  } else {
    const min = minVersion(m[1] ?? m[2]);
    if (!min || !gte(min, [2, 12, 0])) v.push(`Cargo.toml: tauri-plugin-updater must require >= 2.12.0 (got ${m[1] ?? m[2]})`);
  }

  // Rust sources must not override the comparator or enable downgrades.
  const srcDir = path.join(root, "src-tauri/src");
  if (fs.existsSync(srcDir)) {
    const walk = (d) =>
      fs.readdirSync(d, { withFileTypes: true }).flatMap((e) => {
        const p = path.join(d, e.name);
        return e.isDirectory() ? walk(p) : p.endsWith(".rs") ? [p] : [];
      });
    for (const f of walk(srcDir)) {
      const text = fs.readFileSync(f, "utf8");
      if (/default_version_comparator|version_comparator\(|allow_downgrades|allowDowngrades/.test(text)) {
        v.push(`${path.relative(root, f)}: downgrade/comparator override is forbidden`);
      }
    }
  }

  return v;
}

const invoked = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (invoked) {
  const violations = audit(REPO, { release: process.env.RELEASE_AUDIT === "1" || process.argv.includes("--release") });
  if (violations.length) {
    for (const x of violations) console.error(`VIOLATION: ${x}`);
    process.exit(1);
  }
  console.log("audit-updater-config: OK");
}
