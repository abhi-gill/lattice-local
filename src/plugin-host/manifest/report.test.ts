// Honest per-plugin compat report (PLGN-05 crit 1 & 4; D-01 honest model, D-12 pin, D-13 API 1.14.4).
//
// The report is the release bar made visible: four works/partial/unsupported statuses against the
// pinned sha256 + API 1.14.4 + the runtime unsupported-hit list. It MUST match the committed
// compat-expectations.json and FAIL if reality diverges (Pitfall 3 — no silent partial). The
// implemented/unsupported baselines MUST partition the live obsidian-module registry so the scanner
// gate cannot be silently escaped. "Run any plugin" is never the gate.
import { readFileSync, readdirSync, existsSync } from "node:fs";
import { resolve } from "node:path";
import { describe, it, expect, afterEach } from "vitest";
import { mount, unmount, flushSync } from "svelte";
import CompatReport from "../views/CompatReport.svelte";

// Importing bootstrap populates the obsidian-module registry via side effects (see bootstrap.ts).
import "../bootstrap";
import { createApp } from "../obsidian-shim/app";
import { registeredNames } from "../obsidian-shim/index";
import { HitLog } from "../obsidian-shim/hit-log";
import {
  buildReport,
  crossCheckExpectations,
  uncoveredExports,
  IMPLEMENTED_MEMBERS,
  UNSUPPORTED_MEMBERS,
  type CompatExpectations,
  type CompatExpectationEntry,
} from "./report";

const EXPECTATIONS: CompatExpectations = JSON.parse(
  readFileSync(
    resolve(
      process.cwd(),
      ".planning/phases/05-plugin-compat-layer-last/compat-expectations.json",
    ),
    "utf8",
  ),
);

const HEX64 = /^[0-9a-f]{64}$/;

describe("buildReport — the honest per-plugin compat report", () => {
  it("reports the four curated plugins with the committed works/partial/partial statuses", () => {
    const report = buildReport();
    expect(report.plugins.map((p) => p.id)).toEqual([
      "data-files-editor",
      "project-manager",
      "obsidian-git",
      "obsidian-icon-folder",
    ]);
    expect(report.plugins.map((p) => p.status)).toEqual(["works", "works", "partial", "partial"]);
  });

  it("carries sha256 + apiVersion 1.14.4 + a runtime-hit list per plugin", () => {
    const report = buildReport();
    expect(report.apiVersion).toBe("1.14.4");
    for (const p of report.plugins) {
      expect(p.sha256).toMatch(HEX64);
      expect(p.apiVersion).toBe("1.14.4");
      expect(Array.isArray(p.runtimeHits)).toBe(true);
    }
  });

  it("matches the committed compat-expectations for all four (status + sha256 + api)", () => {
    const report = buildReport();
    // crossCheckExpectations throws if any status / sha / api diverges from the committed file.
    expect(() => crossCheckExpectations(report, EXPECTATIONS)).not.toThrow();
    for (const p of report.plugins) {
      const exp = EXPECTATIONS[p.id] as { status: string; sha256: string; api: string };
      expect(p.status).toBe(exp.status);
      expect(p.sha256).toBe(exp.sha256);
      expect(p.apiVersion).toBe(exp.api);
    }
  });

  it("FAILS LOUDLY when a curated status diverges from the committed expectation (Pitfall 3)", () => {
    const report = buildReport();
    // A doctored expectation ("obsidian-git" claimed `works`) must be rejected.
    const tampered = {
      ...EXPECTATIONS,
      "obsidian-git": { ...(EXPECTATIONS["obsidian-git"] as CompatExpectationEntry), status: "works" },
    } as CompatExpectations;
    expect(() => crossCheckExpectations(report, tampered)).toThrow(/obsidian-git/);
  });

  it("surfaces the honest partial reasons, incl. git askpass and icon-folder's deferred explorer + not-yet-auto-invoked post-processors", () => {
    const report = buildReport();
    const git = report.plugins.find((p) => p.id === "obsidian-git")!;
    const icon = report.plugins.find((p) => p.id === "obsidian-icon-folder")!;
    expect(git.reasons.join(" ")).toMatch(/askpass/i);
    expect(icon.reasons.join(" ")).toMatch(/explorer/i);
    // The honest "registered but not auto-invoked by the reading view / editor" caveat (deferred-items.md).
    expect(icon.reasons.join(" ")).toMatch(/auto-?invoke|post-?processor/i);
  });

  it("notes that running any plugin is NEVER the release gate (D-11 release bar)", () => {
    const report = buildReport();
    expect(report.releaseBar.toLowerCase()).toContain("never");
    expect(report.releaseBar.toLowerCase()).toContain("gate");
  });
});

describe("runtime hit list — undeclared unsupported members are flagged (no silent partial)", () => {
  it("flags a runtime unsupported-hit for a member NOT in the declared unsupported baseline", () => {
    const log = new HitLog();
    log.record({ pluginId: "obsidian-git", member: "someBrandNewUnsupportedApi", kind: "unsupported" });
    log.record({ pluginId: "obsidian-git", member: "htmlToMarkdown", kind: "unsupported" }); // declared
    log.record({ pluginId: "obsidian-git", member: "probedUnknownThing", kind: "unknown" }); // unknown != unsupported
    const report = buildReport({ hits: log.hits() });
    const git = report.plugins.find((p) => p.id === "obsidian-git")!;
    expect(git.undeclaredUnsupported).toContain("someBrandNewUnsupportedApi");
    // A declared-unsupported hit is expected, not a silent-partial escape.
    expect(git.undeclaredUnsupported).not.toContain("htmlToMarkdown");
    // Unknown-kind probes are not unsupported escapes.
    expect(git.undeclaredUnsupported).not.toContain("probedUnknownThing");
    // The runtime hits for this plugin are attached.
    expect(git.runtimeHits.map((h) => h.member)).toContain("someBrandNewUnsupportedApi");
  });
});

describe("implemented/unsupported baselines partition the live registry (anti-drift, Pitfall 3)", () => {
  it("every registered obsidian member is in implemented.json XOR unsupported.json", () => {
    // Populate the FULL production registry: `requestUrl` is registered per-activation by createApp
    // (D-05 token binding), so the baseline must be derived from the activated registry, not just the
    // static import side effects. Dummy args — we only need the registration, not a working app.
    try {
      createApp({
        vault: {} as never,
        metadataCache: {} as never,
        token: "drift-check",
        basePath: "/tmp/drift",
        vaultName: "drift",
      });
    } catch {
      // createApp's facade wiring may throw on the stub vault; the requestUrl registration already ran.
    }
    const impl = new Set(IMPLEMENTED_MEMBERS);
    const unsup = new Set(UNSUPPORTED_MEMBERS);
    const registry = registeredNames();
    // implemented.json must be exactly (registry - unsupported): no drift, no stale entries.
    const derived = registry.filter((n) => !unsup.has(n)).sort((a, b) => a.localeCompare(b));
    expect([...impl].sort((a, b) => a.localeCompare(b))).toEqual(derived);
    // No member may be in both lists.
    for (const n of impl) expect(unsup.has(n)).toBe(false);
    // htmlToMarkdown is registered (loud stub) yet declared unsupported, never implemented.
    expect(registry).toContain("htmlToMarkdown");
    expect(unsup.has("htmlToMarkdown")).toBe(true);
    expect(impl.has("htmlToMarkdown")).toBe(false);
  });
});

describe("scanner-gate classify — every curated-plugin export is implemented or declared unsupported", () => {
  it("covers every obsidian export used by the committed synthetic corpus", () => {
    const synthetic = resolve(process.cwd(), "fixtures/plugins/synthetic");
    const used = new Set<string>();
    for (const entry of readdirSync(synthetic, { withFileTypes: true })) {
      if (!entry.isDirectory()) continue;
      const p = resolve(synthetic, entry.name, "plugin-api-surface.json");
      if (!existsSync(p)) continue;
      for (const e of JSON.parse(readFileSync(p, "utf8")).exports ?? []) used.add(e);
    }
    expect(uncoveredExports([...used])).toEqual([]);
  });

  it("flags an obsidian export that is neither implemented nor declared unsupported", () => {
    expect(uncoveredExports(["Plugin", "aMadeUpUndeclaredExport"])).toEqual(["aMadeUpUndeclaredExport"]);
  });
});

describe("CompatReport.svelte — honest, text-only report UI (L-09, D-11)", () => {
  let app: ReturnType<typeof mount> | undefined;
  afterEach(() => {
    if (app) unmount(app);
    app = undefined;
    document.body.replaceChildren();
  });

  it("renders the four plugins with status badge, pinned hash, API version, and the release-bar note", () => {
    const log = new HitLog();
    log.record({ pluginId: "obsidian-git", member: "htmlToMarkdown", kind: "unsupported" });
    const report = buildReport({ hits: log.hits() });
    app = mount(CompatReport, { target: document.body, props: { report } });
    flushSync();

    const rows = document.querySelectorAll('[data-testid="compat-plugin"]');
    expect(rows).toHaveLength(4);
    const statuses = [...document.querySelectorAll('[data-testid="compat-status"]')].map((e) => e.textContent?.trim());
    expect(statuses).toEqual(["works", "works", "partial", "partial"]);
    // Pinned sha256 surfaced (D-12) + API version (D-13).
    const hashes = [...document.querySelectorAll('[data-testid="compat-hash"]')].map((e) => e.getAttribute("title"));
    expect(hashes).toContain("5cf57c38e2ababa0dea270c73961f93eacba74799588d35f1053014f91f4ed9d");
    expect(document.querySelector('[data-testid="compat-api"]')?.textContent).toContain("1.14.4");
    // Release bar is stated plainly.
    expect(document.querySelector('[data-testid="compat-releasebar"]')?.textContent?.toLowerCase()).toContain("never");
    // The runtime unsupported-hit list renders the recorded hit as text (no {@html}).
    const hits = [...document.querySelectorAll('[data-testid="compat-hit"]')].map((e) => e.textContent);
    expect(hits.join(" ")).toContain("htmlToMarkdown");
  });
});
