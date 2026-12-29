// scripts/check-versions.mjs (LCC-27): the four version files must agree, and match the tag when one is given.
// Fixture trees are built in a temp directory; the real repository is checked last.
import { describe, it, expect, afterEach } from "vitest";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { cargoLockVersion, cargoTomlVersion, check, versions } from "../../scripts/check-versions.mjs";

const ROOT = path.resolve(__dirname, "../..");
const dirs: string[] = [];
afterEach(() => {
  for (const d of dirs.splice(0)) fs.rmSync(d, { recursive: true, force: true });
});

interface V {
  pkg?: string;
  conf?: string;
  toml?: string;
  lock?: string;
}

function tree(v: V = {}): string {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), "versions-"));
  dirs.push(d);
  fs.mkdirSync(path.join(d, "src-tauri"));
  fs.writeFileSync(path.join(d, "package.json"), JSON.stringify({ name: "x", version: v.pkg ?? "1.2.3" }));
  fs.writeFileSync(path.join(d, "src-tauri/tauri.conf.json"), JSON.stringify({ productName: "x", version: v.conf ?? "1.2.3" }));
  fs.writeFileSync(
    path.join(d, "src-tauri/Cargo.toml"),
    `[workspace]\nmembers = ["crates/*"]\n\n[package]\nname = "lattice"\nversion = "${v.toml ?? "1.2.3"}"\nedition = "2021"\n\n[dependencies]\nserde = { version = "9.9.9" }\n`,
  );
  fs.writeFileSync(
    path.join(d, "src-tauri/Cargo.lock"),
    `version = 4\n\n[[package]]\nname = "aaa"\nversion = "9.9.9"\n\n[[package]]\nname = "lattice"\nversion = "${v.lock ?? "1.2.3"}"\ndependencies = [\n "aaa",\n]\n\n[[package]]\nname = "lattice-other"\nversion = "7.7.7"\n`,
  );
  return d;
}

describe("check", () => {
  it("accepts four files that agree", () => {
    expect(check(tree())).toEqual([]);
    expect(versions(tree())).toEqual({
      "package.json": "1.2.3",
      "src-tauri/tauri.conf.json": "1.2.3",
      "src-tauri/Cargo.toml": "1.2.3",
      "src-tauri/Cargo.lock (lattice)": "1.2.3",
    });
  });

  it("names package.json when it is the one that drifted (every other file is compared with it)", () => {
    const problems = check(tree({ pkg: "1.2.4" }));
    expect(problems).toHaveLength(3);
    expect(problems[0]).toMatch(/src-tauri\/tauri\.conf\.json is 1\.2\.3 but package\.json is 1\.2\.4/);
  });

  it.each([
    ["tauri.conf.json", { conf: "1.3.0" }, /tauri\.conf\.json is 1\.3\.0 but package\.json is 1\.2\.3/],
    ["Cargo.toml", { toml: "2.0.0" }, /Cargo\.toml is 2\.0\.0 but package\.json is 1\.2\.3/],
    ["Cargo.lock", { lock: "1.2.2" }, /Cargo\.lock \(lattice\) is 1\.2\.2 but package\.json is 1\.2\.3/],
  ])("names the file that drifted: %s", (_name, v, re) => {
    const problems = check(tree(v));
    expect(problems).toHaveLength(1);
    expect(problems[0]).toMatch(re);
  });

  it("is not fooled by another package's version in Cargo.lock or a dependency's version in Cargo.toml", () => {
    const d = tree();
    expect(cargoLockVersion(fs.readFileSync(path.join(d, "src-tauri/Cargo.lock"), "utf8"), "lattice")).toBe("1.2.3");
    expect(cargoTomlVersion(fs.readFileSync(path.join(d, "src-tauri/Cargo.toml"), "utf8"))).toBe("1.2.3");
  });

  it("refuses a value that is not a semantic version", () => {
    const problems = check(tree({ pkg: "1.2", conf: "1.2", toml: "1.2", lock: "1.2" }));
    expect(problems.some((p) => /not a semantic version/.test(p))).toBe(true);
  });

  it("accepts a pre-release version", () => {
    expect(check(tree({ pkg: "1.2.3-rc.1", conf: "1.2.3-rc.1", toml: "1.2.3-rc.1", lock: "1.2.3-rc.1" }))).toEqual([]);
  });

  it("reports an unreadable or incomplete file instead of throwing", () => {
    const d = tree();
    fs.rmSync(path.join(d, "src-tauri/Cargo.lock"));
    expect(check(d)[0]).toMatch(/cannot read the versions/);
    const e = tree();
    fs.writeFileSync(path.join(e, "src-tauri/Cargo.toml"), "[workspace]\nmembers = []\n");
    expect(check(e)[0]).toMatch(/no \[package\] version/);
    const f = tree();
    fs.writeFileSync(path.join(f, "src-tauri/Cargo.lock"), "version = 4\n");
    expect(check(f)[0]).toMatch(/no package "lattice"/);
  });
});

describe("a release tag", () => {
  it("matches when every file equals the tag's version", () => {
    expect(check(tree(), { tag: "v1.2.3" })).toEqual([]);
  });
  it("names every file that differs from the tag", () => {
    const problems = check(tree(), { tag: "v1.2.4" });
    expect(problems).toHaveLength(4);
    expect(problems.every((p) => /but the tag is v1\.2\.4/.test(p))).toBe(true);
  });
  it("refuses a tag that is not vX.Y.Z", () => {
    for (const tag of ["1.2.3", "v1.2", "release-1", ""]) expect(check(tree(), { tag })[0]).toMatch(/not vX\.Y\.Z/);
  });
});

describe("the command line", () => {
  const run = (...args: string[]) =>
    spawnSync(process.execPath, [path.join(ROOT, "scripts/check-versions.mjs"), ...args], { encoding: "utf8" });

  it("exits 0 and says so when the files agree, 1 with the reasons when they do not, 2 on bad usage", () => {
    const ok = run("--root", tree());
    expect(ok.status).toBe(0);
    expect(ok.stdout).toContain("all four files say 1.2.3");
    const bad = run("--root", tree({ toml: "9.9.9" }));
    expect(bad.status).toBe(1);
    expect(bad.stderr).toMatch(/Cargo\.toml is 9\.9\.9/);
    const tagged = run("--root", tree(), "--tag", "v2.0.0");
    expect(tagged.status).toBe(1);
    expect(run("--nonsense").status).toBe(2);
  });
});

describe("this repository", () => {
  it("has four files that agree today", () => {
    expect(check(ROOT)).toEqual([]);
  });
  it("the command exits 0 on the real tree", () => {
    expect(() => execFileSync(process.execPath, [path.join(ROOT, "scripts/check-versions.mjs")], { stdio: "pipe" })).not.toThrow();
  });
});
