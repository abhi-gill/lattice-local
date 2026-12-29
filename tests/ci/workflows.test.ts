// @vitest-environment node
import { describe, it, expect } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { parse } from "yaml";

const root = path.resolve(__dirname, "../..");
const ciText = fs.readFileSync(path.join(root, ".github/workflows/ci.yml"), "utf8");
const relText = fs.readFileSync(path.join(root, ".github/workflows/release.yml"), "utf8");

type Step = { name?: string; if?: string | boolean; uses?: string; run?: string; env?: Record<string, unknown>; with?: Record<string, unknown> };
type Job = { steps?: Step[]; "timeout-minutes"?: number; needs?: unknown };
type Workflow = { on: unknown; jobs: Record<string, Job> };

const ci = parse(ciText) as Workflow;
const rel = parse(relText) as Workflow;

const stepText = (s: Step) => JSON.stringify({ env: s.env ?? {}, run: s.run ?? "", with: s.with ?? {}, uses: s.uses ?? "" });
const mentionsApple = (s: Step) => /APPLE_/.test(stepText(s)) || /verify-signed-artifacts/.test(stepText(s));

// Interpret a GitHub `if` expression over preflight outputs only. Unsupported tokens throw.
type Outputs = { has_apple: string; has_minisign: string; signed: string };
function evalIf(expr: string | boolean | undefined, o: Outputs): boolean {
  if (expr === undefined) return true;
  if (typeof expr === "boolean") return expr;
  let e = expr.trim();
  const m = e.match(/^\$\{\{([\s\S]*)\}\}$/);
  if (m) e = m[1].trim();
  const js = e.replace(/needs\.preflight\.outputs\.(\w+)/g, "o.$1");
  if (!/^[\w.\s'=!&|()]+$/.test(js) || /\b(?:github|matrix|steps|env|secrets)\b/.test(js)) {
    throw new Error(`unsupported if expression: ${expr}`);
  }
  return Boolean(new Function("o", `return (${js});`)(o));
}

// Guard check used for Test 4; takes the YAML text so it can be exercised on a mutated copy.
function allAppleStepsGuarded(text: string): boolean {
  const wf = parse(text) as Workflow;
  for (const [name, job] of Object.entries(wf.jobs)) {
    if (name === "preflight") continue;
    for (const s of job.steps ?? []) {
      if (mentionsApple(s) && !(typeof s.if === "string" && s.if.includes("has_apple"))) return false;
    }
  }
  return true;
}

const releaseSteps = rel.jobs["release-macos"].steps ?? [];
const isSignedBuild = (s: Step) => (s.uses ?? "").startsWith("tauri-apps/tauri-action");
const isUnsignedBuild = (s: Step) => /pnpm tauri build/.test(s.run ?? "");
const isVerify = (s: Step) => /verify-signed-artifacts/.test(s.run ?? "");
const isAscKey = (s: Step) => /APPLE_API_PRIVATE_KEY/.test(stepText(s)) && !isSignedBuild(s);
const isThrowaway = (s: Step) => /signer generate/.test(s.run ?? "");
const isFeedCheck = (s: Step) => /latest\.json/.test(s.run ?? "");

describe("workflow static guards", () => {
  it("Test 1: both workflows parse", () => {
    expect(ci.jobs).toBeTruthy();
    expect(rel.jobs).toBeTruthy();
  });

  it("Test 2: ci.yml has no APPLE_ and uses zero secrets", () => {
    expect(ciText).not.toMatch(/APPLE_/);
    const secrets = [...ciText.matchAll(/secrets\.(\w+)/g)].map((x) => x[1]);
    expect(secrets).toEqual([]);
  });

  it("Test 3: release.yml triggers only tags + workflow_dispatch", () => {
    const on = rel.on as Record<string, unknown>;
    expect(Object.keys(on).sort()).toEqual(["push", "workflow_dispatch"]);
    expect(relText).not.toMatch(/pull_request/);
    expect((on.push as { tags: string[] }).tags).toEqual(["v*"]);
  });

  it("Test 4: every APPLE_/verify step in release.yml is guarded by has_apple", () => {
    expect(allAppleStepsGuarded(relText)).toBe(true);
  });

  it("Test 4b (negative): checker rejects a mutated release.yml with an unguarded APPLE_ step", () => {
    const mutated = relText.replace(/( *)- name: write App Store Connect key\n\s+if:.*\n/, "$1- name: write App Store Connect key\n");
    expect(mutated).not.toEqual(relText);
    expect(allAppleStepsGuarded(mutated)).toBe(false);
  });

  it("Test 5: release.yml has no e2e feature/overlay", () => {
    expect(relText).not.toMatch(/features e2e|tauri\.e2e\.conf/);
  });

  it("Test 6: every uses: is pinned", () => {
    for (const text of [ciText, relText]) {
      const wf = parse(text) as Workflow;
      for (const job of Object.values(wf.jobs)) {
        for (const s of job.steps ?? []) {
          if (!s.uses) continue;
          const [, ref] = s.uses.split("@");
          expect(ref, s.uses).toBeTruthy();
          expect(["main", "master"], s.uses).not.toContain(ref);
        }
      }
    }
  });

  it("Test 7: every job has timeout-minutes", () => {
    for (const wf of [ci, rel]) {
      for (const [name, job] of Object.entries(wf.jobs)) {
        expect(job["timeout-minutes"], name).toBeGreaterThan(0);
      }
    }
  });

  it("Test 8: rust-byte-stability builds dist before cargo test", () => {
    const steps = ci.jobs["rust-byte-stability"].steps ?? [];
    const dist = steps.findIndex((s) => /pnpm build|mkdir -p dist/.test(s.run ?? ""));
    const cargo = steps.findIndex((s) => /cargo test/.test(s.run ?? ""));
    expect(dist).toBeGreaterThanOrEqual(0);
    expect(cargo).toBeGreaterThanOrEqual(0);
    expect(dist).toBeLessThan(cargo);
  });

  it("ci.yml wires audits, rust-byte-stability, and update loop", () => {
    for (const s of ["audit:boundary", "audit-updater-config", "rust-byte-stability", "e2e-update-loop"]) {
      expect(ciText).toContain(s);
    }
  });

  it("release.yml publishes to the current repository and preflight derives all outputs", () => {
    expect(relText).toContain("github.repository_owner");
    const pre = JSON.stringify(rel.jobs.preflight);
    for (const k of ["has_apple", "has_minisign", "signed"]) expect(pre).toContain(k);
  });
});

describe("Test 9: gating matrix", () => {
  const combos: Array<[boolean, boolean]> = [
    [false, false],
    [false, true],
    [true, false],
    [true, true],
  ];
  it.each(combos)("has_apple=%s has_minisign=%s", (a, m) => {
    const o: Outputs = {
      has_apple: String(a),
      has_minisign: String(m),
      signed: String(a && m),
    };
    const runs = (pred: (s: Step) => boolean) => releaseSteps.filter(pred).filter((s) => evalIf(s.if, o));
    const exists = (pred: (s: Step) => boolean) => releaseSteps.filter(pred).length;

    expect(exists(isSignedBuild)).toBe(1);
    expect(exists(isUnsignedBuild)).toBe(1);
    expect(runs(isSignedBuild).length + runs(isUnsignedBuild).length).toBe(1);
    expect(runs(isSignedBuild).length === 1).toBe(a && m);

    for (const pred of [isVerify, isAscKey, isFeedCheck]) {
      expect(exists(pred)).toBeGreaterThan(0);
      expect(runs(pred).length > 0).toBe(a && m);
    }
    expect(exists(isThrowaway)).toBe(1);
    expect(runs(isThrowaway).length === 1).toBe(!m);

    // nothing mentioning APPLE_/verify may run outside (T,T)
    if (!(a && m)) expect(releaseSteps.filter(mentionsApple).filter((s) => evalIf(s.if, o))).toEqual([]);
  });
});

describe("Test 10: signing key availability", () => {
  it("throwaway generation step exports to GITHUB_ENV and builds have a key source", () => {
    const tw = releaseSteps.find(isThrowaway)!;
    expect(tw.run).toMatch(/GITHUB_ENV/);
    expect(tw.run).toMatch(/TAURI_SIGNING_PRIVATE_KEY/);
    const exporter = releaseSteps.some((s) => /GITHUB_ENV/.test(s.run ?? "") && /TAURI_SIGNING_PRIVATE_KEY/.test(s.run ?? "") && !isThrowaway(s));
    for (const b of releaseSteps.filter((s) => isSignedBuild(s) || isUnsignedBuild(s))) {
      const mapped = Boolean(b.env && "TAURI_SIGNING_PRIVATE_KEY" in b.env);
      expect(mapped || exporter).toBe(true);
    }
  });
});
