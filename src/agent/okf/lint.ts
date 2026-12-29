// Pure OKF lint engine: text in, diagnostics out. No IO, no ambient clock (parity gate AGNT-03).
// Mirrors okf-lint's lintBundle plus the vault wrapper (scripts/okf-lint.mjs): scope exclusions are
// applied BEFORE the file set is built, rc severities override/drop, output is sorted and counted.
import { parseFrontmatter } from "../frontmatter";
import type { Fm } from "../frontmatter";
import { LintConfigError, parseLintConfig, selectBundle } from "./scope";
import type { LintConfig } from "./scope";
import { LATEST_VERSION, getRuleSet, isSupported } from "./rules";
import type { BundleFile, RuleContext, Severity, VersionInfo } from "./rules";

export { LintConfigError };

export interface LintInput {
  /** Every candidate file in the vault tree (relPath POSIX-relative). Non-`.md` content is ignored. */
  files: { relPath: string; content: string }[];
  /** Text of `_System/jobs.json`, or null when absent. */
  jobsJson: string | null;
  /** Text of `.okflintrc.json`, or null when absent. */
  okfLintRc: string | null;
  /** Injected clock (content-stale). */
  now: Date;
}

export interface Diagnostic {
  ruleId: string;
  severity: Severity;
  message: string;
  filePath: string;
  line: number;
  column: number;
}

export interface LintResult {
  diagnostics: Diagnostic[];
  errorCount: number;
  warningCount: number;
  version: VersionInfo;
  files: number;
  excluded: number;
  skippedNotUtf8?: number;
}

function resolveVersion(files: BundleFile[], parsed: Map<string, Fm>): VersionInfo {
  const rootIndex = files.find((f) => f.isBundleRootIndex);
  let requested: string | null = null;
  if (rootIndex) {
    const fm = parsed.get(rootIndex.relPath);
    const value = fm?.present && fm.data ? fm.data["okf_version"] : undefined;
    if (value !== undefined && value !== null && value !== "") {
      requested = typeof value === "string" ? value.trim() : String(value);
    }
  }
  const declared = requested !== null && requested !== "";
  const supported = declared && isSupported(requested as string);
  const resolved = supported ? (requested as string) : LATEST_VERSION;
  return { requested: declared ? requested : null, declared, supported, resolved };
}

function applyConfig(diagnostics: Diagnostic[], config: LintConfig): Diagnostic[] {
  const overrides = config.rules;
  if (!overrides) return diagnostics;
  const out: Diagnostic[] = [];
  for (const d of diagnostics) {
    const override = Object.prototype.hasOwnProperty.call(overrides, d.ruleId) ? overrides[d.ruleId] : undefined;
    if (override === undefined) out.push(d);
    else if (override === "off") continue;
    else out.push({ ...d, severity: override });
  }
  return out;
}

export function lintVault(input: LintInput): LintResult {
  // Config problems throw before any file is considered (oracle: loadScope runs first).
  const scope = parseLintConfig(input.jobsJson, input.okfLintRc);
  const contentByPath = new Map(input.files.map((f) => [f.relPath, f.content] as const));
  const selection = selectBundle(
    input.files.map((f) => f.relPath),
    scope.excluded,
  );
  const files: BundleFile[] = selection.files.map((e) => ({
    relPath: e.relPath,
    content: contentByPath.get(e.relPath) ?? "",
    reserved: e.reserved,
    reservedKind: e.reservedKind,
    isBundleRootIndex: e.isBundleRootIndex,
  }));

  const parsed = new Map<string, Fm>();
  for (const f of files) parsed.set(f.relPath, parseFrontmatter(f.content));
  const version = resolveVersion(files, parsed);
  const fileSet = new Set(files.map((f) => f.relPath));

  const raw: Diagnostic[] = [];
  const base = {
    files,
    parsed,
    fileSet,
    version,
    conceptFiles: files.filter((f) => !f.reserved),
    indexFiles: files.filter((f) => f.reservedKind === "index"),
    rootIndex: files.find((f) => f.isBundleRootIndex),
    logFile: files.find((f) => f.reservedKind === "log" && f.relPath === "log.md"),
    now: input.now,
  };
  for (const rule of getRuleSet(version.resolved)) {
    const ctx: RuleContext = {
      ...base,
      report(r) {
        raw.push({
          ruleId: rule.id,
          severity: rule.severity,
          message: r.message,
          filePath: r.filePath,
          line: r.line,
          column: r.column,
        });
      },
    };
    rule.run(ctx);
  }

  const diagnostics = applyConfig(raw, scope.config).sort(
    (a, b) =>
      a.filePath.localeCompare(b.filePath) ||
      a.line - b.line ||
      a.column - b.column ||
      a.ruleId.localeCompare(b.ruleId),
  );
  const errorCount = diagnostics.filter((d) => d.severity === "error").length;
  return {
    diagnostics,
    errorCount,
    warningCount: diagnostics.length - errorCount,
    version,
    files: files.length,
    excluded: selection.excludedCount,
  };
}
