// Pure port of the vault wrapper (scripts/okf-lint.mjs) scope + config semantics and of the
// oracle's loadBundle selection/sort. Takes text and path lists only: no fs, no IPC.

export type RuleSeverity = "off" | "warning" | "error";
const VALID_SEVERITIES: readonly string[] = ["off", "warning", "error"];

export const RC_FILE = ".okflintrc.json";
export const JOBS_FILE = "_System/jobs.json";
const RESERVED_INDEX = "index.md";
const RESERVED_LOG = "log.md";
/** Directory names the oracle never descends into (in addition to every dot-prefixed directory). */
const IGNORED_DIRS: ReadonlySet<string> = new Set(["node_modules", ".git", "dist", "coverage"]);

export class LintConfigError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "LintConfigError";
  }
}

export interface LintConfig {
  rules?: Record<string, RuleSeverity>;
}

export interface LintScope {
  config: LintConfig;
  /** Raw exclusion entries: jobs.json never_read.paths followed by .okflintrc.json exclude. */
  entries: string[];
  excluded: (relPath: string) => boolean;
}

/**
 * One exclusion entry -> matcher over POSIX-relative paths.
 *   `People/` or `People`  that directory and everything under it
 *   `AGENTS.md`            exactly that file
 *   `*.base~`              glob on the BASENAME only (`*` -> `[^/]*`, anchored, metachars escaped)
 */
export function compileExclusion(entry: unknown): (relPath: string) => boolean {
  let e = String(entry).trim().replace(/^\.\//, "");
  if (!e) return () => false;
  if (e.endsWith("/")) e = e.slice(0, -1);
  if (e.includes("*")) {
    const re = new RegExp(
      "^" + e.split("*").map((s) => s.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join("[^/]*") + "$",
    );
    return (rel) => re.test(rel.split("/").pop() as string);
  }
  return (rel) => rel === e || rel.startsWith(e + "/");
}

/** Port of okf-lint parseConfig (messages identical; `source` replaces the absolute rc path). */
function parseRules(raw: string, source: string): { config: LintConfig; parsed: Record<string, unknown> } {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch (error) {
    throw new LintConfigError(`Could not parse ${source}: ${(error as Error).message}`);
  }
  if (typeof parsed !== "object" || parsed === null) {
    throw new LintConfigError(`Invalid config in ${source}: expected an object.`);
  }
  const obj = parsed as Record<string, unknown>;
  const config: LintConfig = {};
  const rules = obj["rules"];
  if (rules !== undefined) {
    if (typeof rules !== "object" || rules === null) {
      throw new LintConfigError(`Invalid config in ${source}: "rules" must be an object.`);
    }
    config.rules = {};
    for (const [id, severity] of Object.entries(rules)) {
      if (!VALID_SEVERITIES.includes(severity as string)) {
        throw new LintConfigError(
          `Invalid config in ${source}: rule "${id}" must be one of ${VALID_SEVERITIES.map((s) => `"${s}"`).join(", ")}.`,
        );
      }
      config.rules[id] = severity as RuleSeverity;
    }
  }
  return { config, parsed: obj };
}

/**
 * Read the two exclusion sources from their text (null = file absent = empty).
 * Scope = jobs.json never_read.paths UNION .okflintrc.json exclude; rc `rules` gives severities.
 * `rcSource` is only used in error messages (the oracle prints the absolute rc path).
 */
export function parseLintConfig(
  jobsText: string | null,
  rcText: string | null,
  rcSource: string = RC_FILE,
): LintScope {
  const entries: string[] = [];
  if (jobsText !== null) {
    try {
      const jobs = JSON.parse(jobsText) as { never_read?: { paths?: Iterable<string> } } | null;
      for (const p of jobs?.never_read?.paths ?? []) entries.push(p);
    } catch (err) {
      throw new LintConfigError(`could not read ${JOBS_FILE}: ${(err as Error).message}`);
    }
  }
  let config: LintConfig = {};
  if (rcText !== null) {
    const r = parseRules(rcText, rcSource); // validates `rules`; ignores other keys
    config = r.config;
    const extra = r.parsed["exclude"] ?? [];
    if (!Array.isArray(extra)) throw new LintConfigError(`${RC_FILE}: "exclude" must be an array`);
    entries.push(...(extra as string[]));
  }
  const matchers = entries.map(compileExclusion);
  return { config, entries, excluded: (rel) => matchers.some((m) => m(rel)) };
}

export interface BundleEntry {
  relPath: string;
  reserved: boolean;
  reservedKind: "index" | "log" | null;
  isBundleRootIndex: boolean;
}

export interface BundleSelection {
  files: BundleEntry[];
  /** Candidates dropped by the exclusion predicate (oracle: full.files.length - bundle.files.length). */
  excludedCount: number;
}

/**
 * Oracle loadBundle selection over a flat list of POSIX relative paths, with the wrapper's
 * exclusion applied BEFORE the file set is built (so excluded files cannot satisfy links).
 *  - only `.md` (case-insensitive, so X.MD counts)
 *  - any directory segment that is dot-prefixed or in IGNORED_DIRS drops the path
 *  - dotted FILES (`.x.md`) are kept, like the oracle. Documented divergence: Lattice's tree
 *    listing hides dot-prefixed names, so the caller will not normally supply them.
 *  - sorted with localeCompare on relPath
 */
export function selectBundle(
  allPaths: readonly string[],
  excluded: (relPath: string) => boolean = () => false,
): BundleSelection {
  const candidates: BundleEntry[] = [];
  for (const relPath of allPaths) {
    if (!relPath.toLowerCase().endsWith(".md")) continue;
    const segments = relPath.split("/");
    const dirs = segments.slice(0, -1);
    if (dirs.some((d) => d.startsWith(".") || IGNORED_DIRS.has(d))) continue;
    const name = (segments[segments.length - 1] as string).toLowerCase();
    const reservedKind = name === RESERVED_INDEX ? "index" : name === RESERVED_LOG ? "log" : null;
    candidates.push({
      relPath,
      reserved: reservedKind !== null,
      reservedKind,
      isBundleRootIndex: relPath === RESERVED_INDEX,
    });
  }
  candidates.sort((a, b) => a.relPath.localeCompare(b.relPath));
  const files = candidates.filter((f) => !excluded(f.relPath));
  return { files, excludedCount: candidates.length - files.length };
}
