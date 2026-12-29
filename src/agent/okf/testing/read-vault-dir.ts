// Test-only (node fs): reads a vault directory into a LintInput. Includes dot directories and
// node_modules so the engine's own skip logic is exercised; only `.git` is never read. Content is
// loaded for `.md` files only (the engine ignores everything else).
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import type { LintInput } from "../lint";

export const FIXED_NOW = new Date("2026-10-25T12:00:00.000Z");

function walk(root: string, rel: string, out: string[]): void {
  for (const entry of readdirSync(join(root, rel), { withFileTypes: true })) {
    if (entry.name === ".git") continue;
    const childRel = rel === "" ? entry.name : `${rel}/${entry.name}`;
    if (entry.isDirectory()) walk(root, childRel, out);
    else if (entry.isFile()) out.push(childRel);
  }
}

export function readVaultDir(root: string, now: Date = FIXED_NOW): LintInput {
  const paths: string[] = [];
  walk(root, "", paths);
  const files = paths.map((relPath) => ({
    relPath,
    content: relPath.toLowerCase().endsWith(".md") ? readFileSync(join(root, relPath), "utf8") : "",
  }));
  const read = (p: string): string | null => (existsSync(join(root, p)) ? readFileSync(join(root, p), "utf8") : null);
  return { files, jobsJson: read("_System/jobs.json"), okfLintRc: read(".okflintrc.json"), now };
}
