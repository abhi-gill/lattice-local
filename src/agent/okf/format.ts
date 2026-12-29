// Display formatter (okf-lint "stylish" layout, no colour). The JSON shape of LintResult is the
// parity contract; this text form is only for human display.
import type { LintResult } from "./lint";

function summary(result: Pick<LintResult, "errorCount" | "warningCount">): string {
  const { errorCount, warningCount } = result;
  const total = errorCount + warningCount;
  if (total === 0) return "✓ No problems found.";
  return `✖ ${total} problem${total === 1 ? "" : "s"} (${errorCount} error${errorCount === 1 ? "" : "s"}, ${warningCount} warning${warningCount === 1 ? "" : "s"})`;
}

export function formatStylish(result: LintResult): string {
  const byFile = new Map<string, LintResult["diagnostics"]>();
  for (const d of result.diagnostics) {
    const list = byFile.get(d.filePath) ?? [];
    list.push(d);
    byFile.set(d.filePath, list);
  }
  const out: string[] = [];
  for (const [filePath, diagnostics] of byFile) {
    out.push(filePath);
    for (const d of diagnostics) {
      const pos = `${d.line}:${d.column}`.padEnd(7);
      const severity = d.severity === "error" ? "error  " : "warning";
      out.push(`  ${pos}  ${severity}  ${d.message}  ${d.ruleId}`);
    }
    out.push("");
  }
  out.push(summary(result));
  return out.join("\n");
}

export function formatJson(result: LintResult): string {
  return JSON.stringify(
    {
      version: result.version,
      errorCount: result.errorCount,
      warningCount: result.warningCount,
      diagnostics: result.diagnostics,
      files: result.files,
      excluded: result.excluded,
    },
    null,
    2,
  );
}
