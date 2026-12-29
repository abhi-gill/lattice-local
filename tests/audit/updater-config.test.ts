// @vitest-environment node
import { describe, it, expect, afterAll } from "vitest";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { audit } from "../../scripts/audit-updater-config.mjs";

const root = path.resolve(__dirname, "../..");
const tmps: string[] = [];

function copyTree(): string {
  const t = fs.mkdtempSync(path.join(os.tmpdir(), "lattice-updater-audit-"));
  tmps.push(t);
  fs.mkdirSync(path.join(t, "src-tauri"), { recursive: true });
  fs.mkdirSync(path.join(t, "scripts"), { recursive: true });
  fs.cpSync(path.join(root, "src-tauri/capabilities"), path.join(t, "src-tauri/capabilities"), { recursive: true });
  for (const f of ["tauri.conf.json", "Cargo.toml"]) {
    fs.cpSync(path.join(root, "src-tauri", f), path.join(t, "src-tauri", f));
  }
  fs.cpSync(path.join(root, "package.json"), path.join(t, "package.json"));
  return t;
}

const VALID_UPDATER = {
  pubkey: "dW50cnVzdGVkIGNvbW1lbnQ6IGV4YW1wbGUgcHVia2V5",
  endpoints: ["https://example.com/releases/latest.json"],
  requireSignedVersion: true,
};

// eslint-disable-next-line @typescript-eslint/no-explicit-any
function mutateJson(file: string, fn: (j: Record<string, any>) => void) {
  const j = JSON.parse(fs.readFileSync(file, "utf8"));
  fn(j);
  fs.writeFileSync(file, JSON.stringify(j, null, 2));
}

const confFile = (t: string) => path.join(t, "src-tauri/tauri.conf.json");

afterAll(() => {
  for (const t of tmps) fs.rmSync(t, { recursive: true, force: true });
});

describe("audit-updater-config", () => {
  it("passes on the real tree with updater disabled (CLI exit 0)", () => {
    expect(audit(root)).toEqual([]);
    const r = spawnSync("node", ["scripts/audit-updater-config.mjs"], { cwd: root, encoding: "utf8" });
    expect(r.status).toBe(0);
  });

  it("flags createUpdaterArtifacts true when plugins.updater is absent", () => {
    const t = copyTree();
    mutateJson(confFile(t), (j) => (j.bundle.createUpdaterArtifacts = true));
    expect(audit(t).some((x) => x.includes("plugins.updater is missing"))).toBe(true);
  });

  it("flags each unsafe updater config mutation when plugins.updater is configured", () => {
    const cases: Array<[string, (j: Record<string, any>) => void]> = [ // eslint-disable-line @typescript-eslint/no-explicit-any
      ["remove requireSignedVersion", (j) => delete j.plugins.updater.requireSignedVersion],
      ["requireSignedVersion false", (j) => (j.plugins.updater.requireSignedVersion = false)],
      ["allowDowngrades false", (j) => (j.plugins.updater.allowDowngrades = false)],
      ["allowDowngrades true", (j) => (j.plugins.updater.allowDowngrades = true)],
      ["dangerous key", (j) => (j.plugins.updater.dangerousInsecureTransportProtocol = true)],
      ["empty pubkey", (j) => (j.plugins.updater.pubkey = "")],
      ["http endpoint", (j) => (j.plugins.updater.endpoints = ["http://example.com/latest.json"])],
      ["createUpdaterArtifacts false", (j) => (j.bundle.createUpdaterArtifacts = false)],
    ];
    for (const [name, fn] of cases) {
      const t = copyTree();
      mutateJson(confFile(t), (j) => {
        j.bundle.createUpdaterArtifacts = true;
        j.plugins = { updater: structuredClone(VALID_UPDATER) };
        fn(j);
      });
      expect(audit(t).length, name).toBeGreaterThan(0);
    }
  });

  it("RELEASE_AUDIT refuses a configured dev pubkey when dev-pubkey.txt exists", () => {
    const t = copyTree();
    const devKey = "dW50cnVzdGVkIGNvbW1lbnQ6IGRldi10ZXN0LWtleQ==";
    fs.writeFileSync(path.join(t, "scripts/dev-pubkey.txt"), devKey);
    mutateJson(confFile(t), (j) => {
      j.bundle.createUpdaterArtifacts = true;
      j.plugins = { updater: { ...VALID_UPDATER, pubkey: devKey } };
    });
    expect(audit(t, { release: false })).toEqual([]);
    const v = audit(t, { release: true });
    expect(v.some((x) => x.includes("dev pubkey"))).toBe(true);
  });

  it("flags a JS updater plugin dependency or updater:* capability permission", () => {
    const t1 = copyTree();
    mutateJson(path.join(t1, "package.json"), (j) => {
      j.dependencies["@tauri-apps/plugin-updater"] = "2.14.0";
    });
    expect(audit(t1).some((x) => x.includes("plugin-updater"))).toBe(true);

    const t2 = copyTree();
    mutateJson(path.join(t2, "src-tauri/capabilities/main.json"), (j) => j.permissions.push("updater:default"));
    expect(audit(t2).some((x) => x.includes("updater:default"))).toBe(true);
  });

  it("requires tauri-plugin-updater >= 2.12.0", () => {
    const t = copyTree();
    const cargo = path.join(t, "src-tauri/Cargo.toml");
    fs.writeFileSync(cargo, fs.readFileSync(cargo, "utf8").replace('tauri-plugin-updater = "2.14"', 'tauri-plugin-updater = "2.10"'));
    expect(audit(t).some((x) => x.includes("2.12"))).toBe(true);
  });
});
