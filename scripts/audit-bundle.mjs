// Secret-leak scan over shipped assets (T-00-28). Never prints matched secret text, only a label.
// Usage: node scripts/audit-bundle.mjs [path...]   (default: dist dist-isolation src-tauri/tauri.conf.json)
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const PATTERNS = [
  ["minisign-secret-key", /untrusted comment: minisign encrypted secret key/],
  ["pem-private-key", /-----BEGIN PRIVATE KEY-----/],
  ["rsa-private-key", /-----BEGIN RSA PRIVATE KEY-----/],
  ["bearer-token", /Bearer [A-Za-z0-9._~+/-]{20,}/],
  ["jwt", /eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{5,}/],
  ["canary-token", /lat_canary_/],
  ["github-pat", /ghp_[A-Za-z0-9]{20,}/],
  ["github-fine-grained-pat", /github_pat_/],
];

function* walk(p) {
  if (!fs.existsSync(p)) return;
  const st = fs.statSync(p);
  if (st.isFile()) {
    yield p;
    return;
  }
  for (const e of fs.readdirSync(p)) {
    if (e === "node_modules") continue;
    yield* walk(path.join(p, e));
  }
}

/** @returns {string[]} findings as "file:line: label" */
export function scan(paths) {
  const findings = [];
  for (const p of paths) {
    for (const file of walk(p)) {
      const lines = fs.readFileSync(file, "latin1").split("\n");
      lines.forEach((line, i) => {
        for (const [label, re] of PATTERNS) {
          if (re.test(line)) findings.push(`${file}:${i + 1}: ${label}`);
        }
      });
    }
  }
  return findings;
}

const invoked = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (invoked) {
  const args = process.argv.slice(2);
  const targets = args.length ? args : ["dist", "dist-isolation", "src-tauri/tauri.conf.json"];
  const findings = scan(targets);
  if (findings.length) {
    for (const f of findings) console.error(`LEAK: ${f}`);
    process.exit(1);
  }
  console.log("audit-bundle: OK");
}
