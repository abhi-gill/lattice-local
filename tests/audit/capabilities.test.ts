// @vitest-environment node
import { describe, it, expect, afterAll } from "vitest";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { audit } from "../../scripts/audit-capabilities.mjs";

const root = path.resolve(__dirname, "../..");
const tmps: string[] = [];

function copyTree(): string {
  const t = fs.mkdtempSync(path.join(os.tmpdir(), "lattice-audit-"));
  tmps.push(t);
  fs.mkdirSync(path.join(t, "src-tauri"), { recursive: true });
  fs.cpSync(path.join(root, "src-tauri/capabilities"), path.join(t, "src-tauri/capabilities"), { recursive: true });
  fs.cpSync(path.join(root, "src-tauri/crates"), path.join(t, "src-tauri/crates"), { recursive: true });
  for (const f of ["tauri.conf.json", "commands.list", "Cargo.toml"]) {
    fs.cpSync(path.join(root, "src-tauri", f), path.join(t, "src-tauri", f));
  }
  fs.mkdirSync(path.join(t, "dist-isolation"));
  fs.cpSync(path.join(root, "dist-isolation/index.js"), path.join(t, "dist-isolation/index.js"));
  fs.cpSync(path.join(root, "package.json"), path.join(t, "package.json"));
  return t;
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
function mutateJson(file: string, fn: (j: Record<string, any>) => void) {
  const j = JSON.parse(fs.readFileSync(file, "utf8"));
  fn(j);
  fs.writeFileSync(file, JSON.stringify(j, null, 2));
}

const capFile = (t: string) => path.join(t, "src-tauri/capabilities/main.json");
const confFile = (t: string) => path.join(t, "src-tauri/tauri.conf.json");

afterAll(() => {
  for (const t of tmps) fs.rmSync(t, { recursive: true, force: true });
});

describe("audit-capabilities", () => {
  it("passes on the real tree", () => {
    expect(audit(root)).toEqual([]);
  });

  it("flags forbidden permission prefixes", () => {
    for (const p of [
      "fs:default",
      "shell:allow-open",
      "http:default",
      "updater:default",
      "opener:default",
      "process:allow-restart",
      "dialog:default",
    ]) {
      const t = copyTree();
      mutateJson(capFile(t), (j) => j.permissions.push(p));
      const v = audit(t);
      expect(v.some((x) => x.includes(`"${p}"`) && x.includes("forbidden")), p).toBe(true);
    }
  });

  it("flags permissions outside the allowlist", () => {
    const t = copyTree();
    mutateJson(capFile(t), (j) => j.permissions.push("core:window:allow-close"));
    expect(audit(t).some((x) => x.includes("core:window:allow-close") && x.includes("allowlist"))).toBe(true);
  });

  it("flags CSP / global tauri / dangerous keys", () => {
    let t = copyTree();
    mutateJson(confFile(t), (j) => (j.app.security.csp["connect-src"] += " https://evil.example"));
    expect(audit(t).some((x) => x.includes("connect-src"))).toBe(true);

    t = copyTree();
    mutateJson(confFile(t), (j) => (j.app.security.csp["script-src"] = "'self' 'unsafe-eval'"));
    expect(audit(t).some((x) => x.includes("unsafe-eval"))).toBe(true);

    t = copyTree();
    mutateJson(confFile(t), (j) => (j.app.withGlobalTauri = true));
    expect(audit(t).some((x) => x.includes("withGlobalTauri"))).toBe(true);

    t = copyTree();
    mutateJson(confFile(t), (j) => (j.app.security.dangerousDisableAssetCspModification = true));
    expect(audit(t).some((x) => x.includes("dangerous"))).toBe(true);

    t = copyTree();
    mutateJson(confFile(t), (j) => (j.plugins = { updater: { dangerousInsecureTransportProtocol: true } }));
    expect(audit(t).some((x) => x.includes("dangerous"))).toBe(true);

    t = copyTree();
    mutateJson(confFile(t), (j) => (j.plugins = { updater: { allowDowngrades: true } }));
    expect(audit(t).some((x) => x.includes("allowDowngrades"))).toBe(true);
  });

  it("flags secret-getter names and command/permission drift", () => {
    let t = copyTree();
    const list = path.join(t, "src-tauri/commands.list");
    fs.writeFileSync(list, fs.readFileSync(list, "utf8") + "get_secret\n");
    let v = audit(t);
    expect(v.some((x) => x.includes("secret-getter"))).toBe(true);
    expect(v.some((x) => x.includes("allow-get-secret"))).toBe(true);

    t = copyTree();
    mutateJson(capFile(t), (j) => j.permissions.push("allow-ghost-cmd"));
    v = audit(t);
    expect(v.some((x) => x.includes("allow-ghost-cmd"))).toBe(true);
  });

  it("real commands.list contains the five Phase 1 vault ops", () => {
    const list = fs.readFileSync(path.join(root, "src-tauri/commands.list"), "utf8").split("\n");
    for (const c of ["vault_tree", "vault_create", "vault_mkdir", "vault_rename", "vault_trash"]) {
      expect(list, c).toContain(c);
    }
  });

  it("flags vault_trash removed from the isolation ALLOWED list", () => {
    const t = copyTree();
    const f = path.join(t, "dist-isolation/index.js");
    fs.writeFileSync(f, fs.readFileSync(f, "utf8").replace('"vault_trash",', ""));
    expect(audit(t).some((x) => x.includes("vault_trash"))).toBe(true);
  });

  it("flags forbidden packages in package.json and Cargo manifests", () => {
    for (const name of [
      "@tauri-apps/plugin-fs",
      "@tauri-apps/plugin-shell",
      "@tauri-apps/plugin-opener",
      "@tauri-apps/plugin-updater",
      "tauri-specta",
      "ts-rs",
    ]) {
      const t = copyTree();
      mutateJson(path.join(t, "package.json"), (j) => ((j.optionalDependencies ??= {})[name] = "1.0.0"));
      expect(audit(t).some((x) => x.includes(name)), name).toBe(true);
    }
    for (const name of ["tauri-plugin-fs", "tauri-plugin-shell", "tauri-plugin-opener", "tauri-specta", "ts-rs"]) {
      let t = copyTree();
      const root_toml = path.join(t, "src-tauri/Cargo.toml");
      fs.writeFileSync(root_toml, fs.readFileSync(root_toml, "utf8") + `\n${name} = "2"\n`);
      expect(audit(t).some((x) => x.includes(name)), `root ${name}`).toBe(true);

      t = copyTree();
      const crate_toml = path.join(t, "src-tauri/crates/redact/Cargo.toml");
      fs.writeFileSync(crate_toml, fs.readFileSync(crate_toml, "utf8") + `\n${name} = "2"\n`);
      expect(audit(t).some((x) => x.includes(name)), `crate ${name}`).toBe(true);
    }
    // Rust updater plugin is explicitly allowed.
    expect(audit(root).some((x) => x.includes("tauri-plugin-updater"))).toBe(false);
  });

  it("flags isolation ALLOWED drift", () => {
    const t = copyTree();
    const hook = path.join(t, "dist-isolation/index.js");
    fs.writeFileSync(hook, fs.readFileSync(hook, "utf8").replace('"app_info",', '"app_info", "rogue_cmd",'));
    expect(audit(t).some((x) => x.includes("ALLOWED"))).toBe(true);
  });
});

describe("audit-bundle", () => {
  const script = path.join(root, "scripts/audit-bundle.mjs");
  const marker = "ZZ-PLANTED-BODY-MARKER-ZZ";

  it("exits 0 on a clean dir and 1 on a planted key, without echoing the secret", () => {
    const clean = fs.mkdtempSync(path.join(os.tmpdir(), "lattice-bundle-"));
    tmps.push(clean);
    fs.writeFileSync(path.join(clean, "a.js"), "console.log('hello');\n");
    expect(spawnSync("node", [script, clean], { encoding: "utf8" }).status).toBe(0);

    const dirty = fs.mkdtempSync(path.join(os.tmpdir(), "lattice-bundle-"));
    tmps.push(dirty);
    fs.writeFileSync(
      path.join(dirty, "k.txt"),
      `x\nuntrusted comment: minisign encrypted secret key\n${marker}\n`,
    );
    const r = spawnSync("node", [script, dirty], { encoding: "utf8" });
    expect(r.status).toBe(1);
    expect(r.stdout + r.stderr).toContain("minisign-secret-key");
    expect(r.stdout + r.stderr).not.toContain(marker);
    expect(r.stdout + r.stderr).not.toContain("encrypted secret key");
  });
});
