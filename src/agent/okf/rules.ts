// Port of the OKF v0.1 / v0.2 rule sets (okf-lint vendored bundle, MitchellSam fork @ 5eae466).
// Message text, severities, scopes and line/column computation are copied from the oracle.
//
// Intentional, documented differences from the oracle:
//  - Every `instanceof Date` branch is dropped. The `yaml` default (core) schema yields strings for
//    timestamps, never Date objects (parity hazard 2), so those branches are dead in the oracle too.
//  - Paths are vault-relative POSIX strings (the oracle uses absolute paths and the wrapper relativises
//    them afterwards). `recommended-index`/`-log`/`okf-version-*` therefore report `index.md`/`log.md`.
//  - The clock is `ctx.now` (injected), never an ambient clock read.
//  - Date ordering for log headings uses an engine-independent day number, not Date.parse.
import { frontmatterKeyLine } from "../frontmatter";
import type { Fm } from "../frontmatter";
import { isIsoDate, isIso8601DateTime } from "./datetime";
import { dirnameOf, extractLinks, footnoteUses, isInternalLink, maskCode, resolveBundlePath, stripLinkSuffix } from "./textutils";

export type Severity = "error" | "warning";

export interface BundleFile {
  relPath: string;
  content: string;
  reserved: boolean;
  reservedKind: "index" | "log" | null;
  isBundleRootIndex: boolean;
}

export interface VersionInfo {
  requested: string | null;
  declared: boolean;
  supported: boolean;
  resolved: string;
}

export interface RuleContext {
  files: BundleFile[];
  parsed: Map<string, Fm>;
  fileSet: Set<string>;
  version: VersionInfo;
  conceptFiles: BundleFile[];
  indexFiles: BundleFile[];
  rootIndex: BundleFile | undefined;
  logFile: BundleFile | undefined;
  now: Date;
  report(input: { filePath: string; line: number; column: number; message: string }): void;
}

export interface Rule {
  id: string;
  severity: Severity;
  run(ctx: RuleContext): void;
}

function fmOf(ctx: RuleContext, file: BundleFile): Fm {
  return ctx.parsed.get(file.relPath) as Fm;
}

function nonEmptyString(value: unknown): string | null {
  return typeof value === "string" && value.trim().length > 0 ? value : null;
}

function isEmptyValue(value: unknown): boolean {
  if (value === undefined || value === null) return true;
  if (typeof value === "string") return value.trim().length === 0;
  if (Array.isArray(value)) return value.length === 0;
  return false;
}

/** JS `String(v)` for the oracle's template interpolations of arbitrary YAML values. */
function show(value: unknown): string {
  return String(value);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

// ---------------------------------------------------------------------------------------------
// v0.1 rules
// ---------------------------------------------------------------------------------------------

const frontmatterPresent: Rule = {
  id: "frontmatter-present",
  severity: "error",
  run(ctx) {
    for (const file of ctx.conceptFiles) {
      if (!fmOf(ctx, file).present) {
        ctx.report({
          filePath: file.relPath,
          line: 1,
          column: 1,
          message:
            "Concept document has no YAML frontmatter block. Every non-reserved `.md` file must start with `---`.",
        });
      }
    }
  },
};

const frontmatterParseable: Rule = {
  id: "frontmatter-parseable",
  severity: "error",
  run(ctx) {
    for (const file of ctx.conceptFiles) {
      const fm = fmOf(ctx, file);
      if (fm.present && fm.parseError) {
        ctx.report({
          filePath: file.relPath,
          line: fm.startLine || 1,
          column: 1,
          message: `Frontmatter could not be parsed as YAML: ${fm.parseError}`,
        });
      }
    }
  },
};

const typeRequired: Rule = {
  id: "type-required",
  severity: "error",
  run(ctx) {
    for (const file of ctx.conceptFiles) {
      const fm = fmOf(ctx, file);
      if (!fm.present || !fm.data) continue;
      if (!nonEmptyString(fm.data["type"])) {
        ctx.report({
          filePath: file.relPath,
          line: frontmatterKeyLine(fm, "type"),
          column: 1,
          message:
            "type" in fm.data
              ? "Frontmatter `type` field must be a non-empty string."
              : "Frontmatter is missing the required `type` field.",
        });
      }
    }
  },
};

const RECOMMENDED_LABELS: Record<string, string> = {
  title: "a human-readable display name",
  description: "a one-line summary",
  timestamp: "an ISO 8601 last-modified time",
};

const recommendedFieldRules: Rule[] = ["title", "description", "timestamp"].map((field) => ({
  id: `recommended-${field}`,
  severity: "warning" as const,
  run(ctx: RuleContext) {
    for (const file of ctx.conceptFiles) {
      const fm = fmOf(ctx, file);
      if (!fm.present || !fm.data) continue;
      if (isEmptyValue(fm.data[field])) {
        ctx.report({
          filePath: file.relPath,
          line: fm.startLine || 1,
          column: 1,
          message: `Missing recommended \`${field}\` field (${RECOMMENDED_LABELS[field]}).`,
        });
      }
    }
  },
}));

const tagsType: Rule = {
  id: "tags-type",
  severity: "warning",
  run(ctx) {
    for (const file of ctx.conceptFiles) {
      const fm = fmOf(ctx, file);
      if (!fm.present || !fm.data) continue;
      const tags = fm.data["tags"];
      if (tags === undefined || tags === null) continue;
      const line = frontmatterKeyLine(fm, "tags");
      if (!Array.isArray(tags)) {
        ctx.report({
          filePath: file.relPath,
          line,
          column: 1,
          message: "`tags` should be a YAML list, e.g. `tags: [analytics, customer]`.",
        });
      } else if (!tags.every((t) => typeof t === "string")) {
        ctx.report({ filePath: file.relPath, line, column: 1, message: "`tags` should contain only strings." });
      }
    }
  },
};

const timestampFormat: Rule = {
  id: "timestamp-format",
  severity: "warning",
  run(ctx) {
    for (const file of ctx.conceptFiles) {
      const fm = fmOf(ctx, file);
      if (!fm.present || !fm.data) continue;
      const ts = fm.data["timestamp"];
      if (isEmptyValue(ts)) continue;
      const ok = typeof ts === "string" && isIso8601DateTime(ts);
      if (!ok) {
        ctx.report({
          filePath: file.relPath,
          line: frontmatterKeyLine(fm, "timestamp"),
          column: 1,
          message: "`timestamp` should be an ISO 8601 datetime, e.g. `2026-05-22T10:00:00Z`.",
        });
      }
    }
  },
};

const indexFrontmatter: Rule = {
  id: "index-frontmatter",
  severity: "error",
  run(ctx) {
    for (const file of ctx.indexFiles) {
      if (file.isBundleRootIndex) continue;
      const fm = fmOf(ctx, file);
      if (fm.present) {
        ctx.report({
          filePath: file.relPath,
          line: fm.startLine || 1,
          column: 1,
          message:
            "Reserved `index.md` files must not contain frontmatter (only the bundle-root index may, to declare `okf_version`).",
        });
      }
    }
  },
};

const indexVersionKey: Rule = {
  id: "index-version-key",
  severity: "error",
  run(ctx) {
    const root = ctx.rootIndex;
    if (!root) return;
    const fm = fmOf(ctx, root);
    if (!fm.present || !fm.data) return;
    for (const key of Object.keys(fm.data)) {
      if (key !== "okf_version") {
        ctx.report({
          filePath: root.relPath,
          line: frontmatterKeyLine(fm, key),
          column: 1,
          message: `Bundle-root \`index.md\` frontmatter may only contain \`okf_version\`; found unexpected key \`${key}\`.`,
        });
      }
    }
  },
};

const recommendedIndex: Rule = {
  id: "recommended-index",
  severity: "warning",
  run(ctx) {
    if (!ctx.rootIndex) {
      ctx.report({
        filePath: "index.md",
        line: 1,
        column: 1,
        message: "Bundle has no root `index.md`. Adding one provides a navigable, grouped listing of concepts.",
      });
    }
  },
};

const recommendedLog: Rule = {
  id: "recommended-log",
  severity: "warning",
  run(ctx) {
    if (!ctx.logFile) {
      ctx.report({
        filePath: "log.md",
        line: 1,
        column: 1,
        message:
          "Bundle has no `log.md`. Adding one records the update history and aids consumers tracking changes.",
      });
    }
  },
};

function collectLogHeadings(content: string): { text: string; line: number }[] {
  const headings: { text: string; line: number }[] = [];
  const lines = content.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const match = /^##\s+(.+?)\s*$/.exec(lines[i] as string);
    if (match) headings.push({ text: match[1] as string, line: i + 1 });
  }
  return headings;
}

/**
 * Engine-independent stand-in for Date.parse on a validated YYYY-MM-DD string: days since
 * 0000-03-01 (proleptic Gregorian). Day overflow (2026-02-30) rolls into the next month exactly
 * like V8's Date.parse, so ordering comparisons agree.
 */
export function isoDateDayNumber(text: string): number {
  const y0 = Number(text.slice(0, 4));
  const m = Number(text.slice(5, 7));
  const d = Number(text.slice(8, 10));
  const y = m <= 2 ? y0 - 1 : y0;
  const era = Math.floor(y / 400);
  const yoe = y - era * 400;
  const mp = (m + 9) % 12;
  const doy = Math.floor((153 * mp + 2) / 5);
  const doe = yoe * 365 + Math.floor(yoe / 4) - Math.floor(yoe / 100) + doy;
  return era * 146097 + doe + (d - 1);
}

const logDateFormat: Rule = {
  id: "log-date-format",
  severity: "error",
  run(ctx) {
    if (!ctx.logFile) return;
    for (const heading of collectLogHeadings(ctx.logFile.content)) {
      if (!isIsoDate(heading.text)) {
        ctx.report({
          filePath: ctx.logFile.relPath,
          line: heading.line,
          column: 1,
          message: `Log entry headings must use ISO 8601 \`YYYY-MM-DD\` form; found \`${heading.text}\`.`,
        });
      }
    }
  },
};

const logDateOrder: Rule = {
  id: "log-date-order",
  severity: "warning",
  run(ctx) {
    if (!ctx.logFile) return;
    const dated = collectLogHeadings(ctx.logFile.content).filter((h) => isIsoDate(h.text));
    for (let i = 1; i < dated.length; i++) {
      const prev = dated[i - 1] as { text: string; line: number };
      const curr = dated[i] as { text: string; line: number };
      if (isoDateDayNumber(curr.text) > isoDateDayNumber(prev.text)) {
        ctx.report({
          filePath: ctx.logFile.relPath,
          line: curr.line,
          column: 1,
          message: `Log entries should be newest-first; \`${curr.text}\` is newer than the preceding \`${prev.text}\`.`,
        });
      }
    }
  },
};

function bodyLines(file: BundleFile, fm: Fm): { text: string; startLine: number } {
  return { text: file.content.split(/\r?\n/).slice(fm.bodyStartLine - 1).join("\n"), startLine: fm.bodyStartLine };
}

/** Root-relative key the oracle's `resolve()` would produce for a link target (hazard 4). */
function linkKey(fromRel: string, stripped: string): string {
  if (stripped.startsWith("/")) {
    const rest = stripped.slice(1);
    // oracle: resolve(root, "/x") yields the absolute path "/x" (outside the bundle): never in the set.
    if (rest.startsWith("/")) return "\0outside";
    return resolveBundlePath("", rest);
  }
  return resolveBundlePath(dirnameOf(fromRel), stripped);
}

const validLinks: Rule = {
  id: "valid-links",
  severity: "warning",
  run(ctx) {
    for (const file of ctx.files) {
      const fm = fmOf(ctx, file);
      const body = bodyLines(file, fm);
      for (const link of extractLinks(body.text, body.startLine)) {
        if (!isInternalLink(link.target)) continue;
        const stripped = stripLinkSuffix(link.target);
        if (!stripped || !stripped.toLowerCase().endsWith(".md")) continue;
        if (!ctx.fileSet.has(linkKey(file.relPath, stripped))) {
          ctx.report({
            filePath: file.relPath,
            line: link.line,
            column: link.column,
            message: `Cross-link \`${link.target}\` does not resolve to a file in the bundle.`,
          });
        }
      }
    }
  },
};

const preferAbsoluteLinks: Rule = {
  id: "prefer-absolute-links",
  severity: "warning",
  run(ctx) {
    for (const file of ctx.files) {
      const fm = fmOf(ctx, file);
      const body = bodyLines(file, fm);
      for (const link of extractLinks(body.text, body.startLine)) {
        if (!isInternalLink(link.target)) continue;
        if (link.target.startsWith("/")) continue;
        ctx.report({
          filePath: file.relPath,
          line: link.line,
          column: link.column,
          message: `Prefer a bundle-absolute link (e.g. \`/path/to/doc.md\`) over the relative link \`${link.target}\`.`,
        });
      }
    }
  },
};

const okfVersionDeclared: Rule = {
  id: "okf-version-declared",
  severity: "warning",
  run(ctx) {
    if (ctx.version.declared) return;
    ctx.report({
      filePath: ctx.rootIndex?.relPath ?? "index.md",
      line: 1,
      column: 1,
      message: `Bundle does not declare an OKF version. Add \`okf_version: "${ctx.version.resolved}"\` to the bundle-root \`index.md\`; validating against the latest supported version (${ctx.version.resolved}).`,
    });
  },
};

const okfVersionSupported: Rule = {
  id: "okf-version-supported",
  severity: "warning",
  run(ctx) {
    if (!ctx.version.declared || ctx.version.supported) return;
    const fm = ctx.rootIndex ? fmOf(ctx, ctx.rootIndex) : undefined;
    ctx.report({
      filePath: ctx.rootIndex?.relPath ?? "index.md",
      line: fm ? frontmatterKeyLine(fm, "okf_version") : 1,
      column: 1,
      message: `Declared OKF version \`${ctx.version.requested}\` is not supported; validating against the latest supported version (${ctx.version.resolved}).`,
    });
  },
};

const okfVersionFormat: Rule = {
  id: "okf-version-format",
  severity: "warning",
  run(ctx) {
    const root = ctx.rootIndex;
    if (!root) return;
    const fm = fmOf(ctx, root);
    if (!fm.present || !fm.data) return;
    const value = fm.data["okf_version"];
    if (value === undefined || value === null) return;
    if (typeof value !== "string") {
      ctx.report({
        filePath: root.relPath,
        line: frontmatterKeyLine(fm, "okf_version"),
        column: 1,
        message: `\`okf_version\` should be a quoted string (e.g. "${ctx.version.resolved}") so versions like "0.10" are not parsed as numbers.`,
      });
    }
  },
};

export const RULES_V01: readonly Rule[] = [
  frontmatterPresent,
  frontmatterParseable,
  typeRequired,
  ...recommendedFieldRules,
  tagsType,
  timestampFormat,
  indexFrontmatter,
  indexVersionKey,
  recommendedIndex,
  recommendedLog,
  logDateFormat,
  logDateOrder,
  validLinks,
  preferAbsoluteLinks,
  okfVersionDeclared,
  okfVersionSupported,
  okfVersionFormat,
];

// ---------------------------------------------------------------------------------------------
// v0.2 rules
// ---------------------------------------------------------------------------------------------

const RETIRED_RULE_IDS: ReadonlySet<string> = new Set(["recommended-timestamp", "timestamp-format"]);
const inheritedRules = RULES_V01.filter((rule) => !RETIRED_RULE_IDS.has(rule.id));
const ACTOR_RE = /^(?:human:[\w.-]+|process:[\w.-]+|[\w.-]+\/[\w.:+-]+)$/;
const VALID_STATUS: ReadonlySet<string> = new Set(["draft", "stable", "deprecated"]);

interface Doc {
  file: BundleFile;
  fm: Fm;
  data: Record<string, unknown>;
}

function* documents(ctx: RuleContext): Generator<Doc> {
  for (const file of ctx.conceptFiles) {
    const fm = fmOf(ctx, file);
    if (!fm.present || !fm.data) continue;
    yield { file, fm, data: fm.data };
  }
}

function asDateTimeString(value: unknown): string | null {
  if (typeof value === "string" && value.trim().length > 0) return value;
  return null;
}

function checkTrustEntry(ctx: RuleContext, doc: Doc, key: string, entry: unknown, label: string): void {
  const line = frontmatterKeyLine(doc.fm, key);
  const filePath = doc.file.relPath;
  if (!isRecord(entry)) {
    ctx.report({ filePath, line, column: 1, message: `\`${label}\` should be a mapping with \`by\` (and ideally \`at\`).` });
    return;
  }
  const by = entry["by"];
  if (by === undefined || by === null || by === "") {
    ctx.report({ filePath, line, column: 1, message: `\`${label}.by\` is required and names an actor (§5.2, §7).` });
  } else if (typeof by !== "string" || !ACTOR_RE.test(by)) {
    ctx.report({
      filePath,
      line,
      column: 1,
      message: `\`${label}.by: ${show(by)}\` does not match the actor convention — \`<producer>/<version>\`, \`human:<id>\`, or \`process:<id>\` (§7). Trust tiers key off the \`human:\` prefix, so a malformed actor is silently untrusted.`,
    });
  }
  const at = asDateTimeString(entry["at"]);
  if (entry["at"] !== undefined && entry["at"] !== null && (at === null || !isIso8601DateTime(at))) {
    ctx.report({
      filePath,
      line,
      column: 1,
      message: `\`${label}.at\` should be an ISO 8601 datetime, e.g. \`2026-06-20T22:53:05Z\` (§5.2).`,
    });
  }
}

const recommendedGenerated: Rule = {
  id: "recommended-generated",
  severity: "warning",
  run(ctx) {
    for (const { file, fm, data } of documents(ctx)) {
      const generated = data["generated"];
      if (generated === undefined || generated === null) {
        ctx.report({
          filePath: file.relPath,
          line: fm.startLine || 1,
          column: 1,
          message:
            "Missing recommended `generated` block (`{ by, at }`) recording who produced this content and when (§5.2). v0.2 replaces v0.1's `timestamp` with `generated.at`.",
        });
      }
    }
  },
};

const generatedShape: Rule = {
  id: "generated-shape",
  severity: "warning",
  run(ctx) {
    for (const doc of documents(ctx)) {
      const generated = doc.data["generated"];
      if (generated === undefined || generated === null) continue;
      checkTrustEntry(ctx, doc, "generated", generated, "generated");
    }
  },
};

const verifiedShape: Rule = {
  id: "verified-shape",
  severity: "warning",
  run(ctx) {
    for (const doc of documents(ctx)) {
      const verified = doc.data["verified"];
      if (verified === undefined || verified === null) continue;
      const entries: unknown[] = Array.isArray(verified) ? verified : [verified];
      for (const entry of entries) checkTrustEntry(ctx, doc, "verified", entry, "verified[]");
    }
  },
};

const statusValue: Rule = {
  id: "status-value",
  severity: "warning",
  run(ctx) {
    for (const { file, fm, data } of documents(ctx)) {
      const status = data["status"];
      if (status === undefined || status === null) continue;
      if (typeof status !== "string" || !VALID_STATUS.has(status)) {
        ctx.report({
          filePath: file.relPath,
          line: frontmatterKeyLine(fm, "status"),
          column: 1,
          message: `\`status: ${show(status)}\` is not one of \`draft\`, \`stable\`, \`deprecated\` (§5.4). Absent \`status\` means \`stable\`.`,
        });
      }
    }
  },
};

const staleAfterFormat: Rule = {
  id: "stale-after-format",
  severity: "warning",
  run(ctx) {
    for (const { file, fm, data } of documents(ctx)) {
      const value = data["stale_after"];
      if (value === undefined || value === null) continue;
      const text = show(value);
      if (!isIsoDate(text)) {
        ctx.report({
          filePath: file.relPath,
          line: frontmatterKeyLine(fm, "stale_after"),
          column: 1,
          message: `\`stale_after: ${text}\` must be an absolute \`YYYY-MM-DD\` date, not a relative TTL (§5.5).`,
        });
      }
    }
  },
};

const contentStale: Rule = {
  id: "content-stale",
  severity: "warning",
  run(ctx) {
    const today = ctx.now.toISOString().slice(0, 10);
    for (const { file, fm, data } of documents(ctx)) {
      const value = data["stale_after"];
      if (value === undefined || value === null) continue;
      const text = show(value);
      if (!isIsoDate(text)) continue;
      if (today >= text) {
        ctx.report({
          filePath: file.relPath,
          line: frontmatterKeyLine(fm, "stale_after"),
          column: 1,
          message: `Stale: \`stale_after\` was ${text} and today is ${today} (§5.5). Re-derive the content, or extend the horizon deliberately.`,
        });
      }
    }
  },
};

const sourcesShape: Rule = {
  id: "sources-shape",
  severity: "warning",
  run(ctx) {
    for (const { file, fm, data } of documents(ctx)) {
      const sources = data["sources"];
      if (sources === undefined || sources === null) continue;
      const line = frontmatterKeyLine(fm, "sources");
      const filePath = file.relPath;
      if (!Array.isArray(sources)) {
        ctx.report({ filePath, line, column: 1, message: "`sources` should be a YAML list of entries (§5.1)." });
        continue;
      }
      for (const entry of sources as unknown[]) {
        if (!isRecord(entry)) {
          ctx.report({ filePath, line, column: 1, message: "Each `sources` entry should be a mapping (§5.1)." });
          continue;
        }
        const resource = entry["resource"];
        if (resource === undefined || resource === null || resource === "") {
          ctx.report({
            filePath,
            line,
            column: 1,
            message:
              "`resource` is REQUIRED within a `sources` entry — either a followable artifact or a scope descriptor (§5.1).",
          });
        }
        const author = entry["author"];
        if (author !== undefined && author !== null && author !== "") {
          if (typeof author !== "string" || !ACTOR_RE.test(author)) {
            ctx.report({
              filePath,
              line,
              column: 1,
              message: `\`sources[].author: ${show(author)}\` does not match the actor convention (§7).`,
            });
          }
        }
      }
    }
  },
};

const footnoteSourceId: Rule = {
  id: "footnote-source-id",
  severity: "warning",
  run(ctx) {
    for (const { file, fm, data } of documents(ctx)) {
      const sources = data["sources"];
      const ids = new Set<string>();
      if (Array.isArray(sources)) {
        for (const entry of sources as unknown[]) {
          if (isRecord(entry)) {
            const id = entry["id"];
            if (typeof id === "string" && id.length > 0) ids.add(id);
          }
        }
      }
      if (ids.size === 0) continue;
      const body = bodyLines(file, fm).text;
      for (const label of footnoteUses(maskCode(body))) {
        if (ids.has(label)) continue;
        ctx.report({
          filePath: file.relPath,
          line: frontmatterKeyLine(fm, "sources"),
          column: 1,
          message: `Footnote \`[^${label}]\` has no matching \`sources[].id\`. The label is the join key into \`sources\`; labels are keyed rather than positional so they survive reordering (§5.1).`,
        });
      }
    }
  },
};

const legacyTimestamp: Rule = {
  id: "legacy-timestamp",
  severity: "warning",
  run(ctx) {
    for (const { file, fm, data } of documents(ctx)) {
      if (data["timestamp"] === undefined) continue;
      ctx.report({
        filePath: file.relPath,
        line: frontmatterKeyLine(fm, "timestamp"),
        column: 1,
        message:
          "`timestamp` is superseded by `generated.at` (§13.1). Consumers MAY still fall back to it, but new content should use `generated`.",
      });
    }
  },
};

const legacyCitations: Rule = {
  id: "legacy-citations",
  severity: "warning",
  run(ctx) {
    for (const { file, fm } of documents(ctx)) {
      const body = file.content.split(/\r?\n/).slice(fm.bodyStartLine - 1);
      const masked = maskCode(body.join("\n")).split(/\r?\n/);
      for (let i = 0; i < masked.length; i++) {
        if (/^#{1,6}\s*Citations\s*$/i.test(masked[i] as string)) {
          ctx.report({
            filePath: file.relPath,
            line: fm.bodyStartLine + i,
            column: 1,
            message:
              "A body `# Citations` list was superseded by frontmatter `sources` (§13.1). Move provenance into `sources`, and attribute individual claims with footnotes keyed to `sources[].id`.",
          });
          break;
        }
      }
    }
  },
};

export const RULES_V02: readonly Rule[] = [
  ...inheritedRules,
  recommendedGenerated,
  generatedShape,
  verifiedShape,
  statusValue,
  staleAfterFormat,
  contentStale,
  sourcesShape,
  footnoteSourceId,
  legacyTimestamp,
  legacyCitations,
];

export const LATEST_VERSION = "0.2";
const RULE_SETS: Readonly<Record<string, readonly Rule[]>> = { "0.1": RULES_V01, "0.2": RULES_V02 };
export const SUPPORTED_VERSIONS: readonly string[] = Object.keys(RULE_SETS).sort();

export function isSupported(version: string): boolean {
  return Object.prototype.hasOwnProperty.call(RULE_SETS, version);
}

export function getRuleSet(version: string): readonly Rule[] {
  return RULE_SETS[version] ?? RULES_V02;
}
