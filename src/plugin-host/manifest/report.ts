// Honest per-plugin compatibility report (PLGN-05 success criteria 1 & 4; D-01 honest model, D-11
// release bar, D-12 strict hash pin, D-13 API 1.14.4).
//
// The report is the project's release bar made visible: for each curated, hash-pinned plugin it
// records works/partial/unsupported against the pinned sha256 + API 1.14.4, the measured supported
// surface, the honest partial reasons, AND the live runtime unsupported-hit list from the compat hit
// log (Pattern 3). It is READ-ONLY — it adds no privileged surface and no new plugin_* command (D-04);
// the UI (CompatReport.svelte) renders it as text (no {@html}, L-09).
//
// THE CORE INVARIANT (Pitfall 3 — no silent partial):
//   1. `crossCheckExpectations` fails LOUDLY if any reported status / sha256 / api / honest reason
//      diverges from the committed compat-expectations.json (DFE works, PM works, git partial,
//      icon-folder partial). Reality can never silently drift away from the recorded statuses.
//   2. A runtime unsupported-hit whose member is NOT in the declared `unsupported.json` baseline is
//      surfaced per plugin as `undeclaredUnsupported` — a plugin cannot quietly lean on an
//      unsupported API without it showing up in the report.
//   3. `uncoveredExports` is the shared classifier behind the scanner gate
//      (scripts/scan-plugin-api.mjs --check): every obsidian export a curated plugin uses must be in
//      implemented.json OR unsupported.json. "Run any plugin" is NEVER the release gate.
import { compatHitLog, type CompatHit, type HitLog } from "../obsidian-shim/hit-log";
import { CURATED, CURATED_API_VERSION, type CompatStatus, type CuratedPlugin } from "./curated";
import implementedJson from "./implemented.json";
import unsupportedJson from "./unsupported.json";

/** The obsidian named exports the shim IMPLEMENTS (derived from the registry; see implemented.json). */
export const IMPLEMENTED_MEMBERS: readonly string[] = implementedJson.members;
/** The obsidian named exports explicitly declared UNSUPPORTED (loud-fail; see unsupported.json). */
export const UNSUPPORTED_MEMBERS: readonly string[] = unsupportedJson.members;

const IMPLEMENTED_SET: ReadonlySet<string> = new Set(IMPLEMENTED_MEMBERS);
const UNSUPPORTED_SET: ReadonlySet<string> = new Set(UNSUPPORTED_MEMBERS);

/** The release bar, made explicit in the report (D-11): tested statuses, never "run any plugin". */
export const RELEASE_BAR_NOTE =
  "The release bar is the four recorded, tested per-plugin statuses against the pinned hashes at API " +
  "1.14.4 — running an arbitrary plugin is NEVER the release gate (D-11). A plugin runs inside the " +
  "app; a `works`/`partial` status means tested-works, and `partial` lists exactly what is not supported.";

/** One plugin's line in the honest compat report. */
export interface PluginCompat {
  /** Curated id. */
  id: string;
  /** Pinned release version. */
  version: string;
  /** Pinned main.js sha256 (D-12). */
  sha256: string;
  /** Host-reported Obsidian API version (D-13). */
  apiVersion: string;
  /** Honest works/partial/unsupported status (from the curated manifest, cross-checked below). */
  status: CompatStatus;
  /** Short status note. */
  note: string;
  /** The measured supported surface (empty for a clean `works` plugin). */
  supported: readonly string[];
  /** The honest partial reasons (empty for a clean `works` plugin). */
  reasons: readonly string[];
  /** The runtime unsupported/unknown/extension hits recorded for THIS plugin this session. */
  runtimeHits: CompatHit[];
  /**
   * Members this plugin touched at runtime that loud-failed as `unsupported` but are NOT in the
   * declared unsupported.json baseline — a silent-partial escape that must be visible (Pitfall 3).
   */
  undeclaredUnsupported: string[];
}

/** The full report model. */
export interface CompatReport {
  apiVersion: string;
  /** Explicit "run any plugin is never the gate" statement (D-11). */
  releaseBar: string;
  /** The declared unsupported baseline (the loud-fail obsidian exports). */
  declaredUnsupported: readonly string[];
  /** Count of implemented obsidian members (for the report header). */
  implementedCount: number;
  plugins: PluginCompat[];
}

/** Options for `buildReport` (defaults: live `compatHitLog` + the committed CURATED manifest). */
export interface BuildReportOptions {
  /** Runtime hits to attribute per plugin; defaults to the process-wide `compatHitLog`. */
  hits?: readonly CompatHit[];
  /** Curated set to report on; defaults to the committed CURATED manifest. */
  curated?: readonly CuratedPlugin[];
  /** Hit log to read from when `hits` is not supplied (test seam). */
  log?: HitLog;
}

/** Shape of the committed compat-expectations.json (keyed by curated id + a top-level `api`). */
export interface CompatExpectationEntry {
  status: CompatStatus;
  version: string;
  sha256: string;
  api: string;
  proven?: string;
  note?: string;
  supported?: string[];
  reasons?: string[];
}
export type CompatExpectations = {
  api: string;
  [pluginId: string]: CompatExpectationEntry | string;
};

function dedupe(values: string[]): string[] {
  return [...new Set(values)];
}

/**
 * Build the honest per-plugin compat report from the curated manifest + the runtime hit log. Pure:
 * it reads no privileged surface and persists nothing (the hit log's own persistence is elsewhere).
 */
export function buildReport(opts: BuildReportOptions = {}): CompatReport {
  const curated = opts.curated ?? CURATED;
  const hits = opts.hits ?? (opts.log ?? compatHitLog).hits();

  const plugins: PluginCompat[] = curated.map((c) => {
    const runtimeHits = hits.filter((h) => h.pluginId === c.id);
    const undeclaredUnsupported = dedupe(
      runtimeHits
        .filter((h) => h.kind === "unsupported" && !UNSUPPORTED_SET.has(h.member))
        .map((h) => h.member),
    );
    return {
      id: c.id,
      version: c.version,
      sha256: c.sha256,
      apiVersion: CURATED_API_VERSION,
      status: c.compat,
      note: c.note,
      supported: c.supported ?? [],
      reasons: c.reasons ?? [],
      runtimeHits,
      undeclaredUnsupported,
    };
  });

  return {
    apiVersion: CURATED_API_VERSION,
    releaseBar: RELEASE_BAR_NOTE,
    declaredUnsupported: UNSUPPORTED_MEMBERS,
    implementedCount: IMPLEMENTED_MEMBERS.length,
    plugins,
  };
}

function arraysEqual(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && a.every((v, i) => v === b[i]);
}

/**
 * Cross-check the report against the committed compat-expectations.json. THROWS on any divergence of
 * status, sha256, api, or the recorded honest reasons — so a plugin can never silently drift away
 * from its committed, tested status (Pitfall 3; D-12). Called by report.test.ts (the CI guard).
 */
export function crossCheckExpectations(report: CompatReport, expectations: CompatExpectations): void {
  for (const p of report.plugins) {
    const raw = expectations[p.id];
    if (!raw || typeof raw === "string") {
      throw new Error(`compat report: no committed expectation for curated plugin "${p.id}"`);
    }
    const exp = raw;
    if (exp.status !== p.status) {
      throw new Error(
        `compat report: "${p.id}" status "${p.status}" diverges from committed expectation "${exp.status}" (no silent partial, Pitfall 3)`,
      );
    }
    if (exp.sha256 !== p.sha256) {
      throw new Error(`compat report: "${p.id}" sha256 diverges from the pinned expectation (D-12)`);
    }
    const expApi = exp.api ?? expectations.api;
    if (expApi !== p.apiVersion) {
      throw new Error(`compat report: "${p.id}" apiVersion "${p.apiVersion}" diverges from committed "${expApi}" (D-13)`);
    }
    if (exp.supported && !arraysEqual(exp.supported, p.supported)) {
      throw new Error(`compat report: "${p.id}" supported[] diverges from the committed expectation`);
    }
    if (exp.reasons && !arraysEqual(exp.reasons, p.reasons)) {
      throw new Error(`compat report: "${p.id}" reasons[] diverges from the committed expectation`);
    }
  }
}

/**
 * The scanner-gate classifier (shared with scripts/scan-plugin-api.mjs): given the obsidian exports a
 * plugin uses, return the ones that are NEITHER implemented NOR declared unsupported. A non-empty
 * result FAILS the gate — every curated-plugin member must be in exactly one baseline (Pitfall 3).
 */
export function uncoveredExports(usedExports: readonly string[]): string[] {
  return dedupe(usedExports.filter((e) => !IMPLEMENTED_SET.has(e) && !UNSUPPORTED_SET.has(e))).sort((a, b) =>
    a.localeCompare(b),
  );
}
