// Exact port of the OKF oracle's parseFrontmatter / frontmatterKeyLine (okf-lint). Pure, no IO.
// Shared by the PM board, jobs, review and lint code. The closing-fence rule (a line that is
// exactly `---`) intentionally differs from the Rust vault-index detector, which also accepts `...`.
import { parse } from "yaml";

export interface Fm {
  present: boolean;
  data: Record<string, unknown> | null;
  raw: string | null;
  startLine: number;
  endLine: number;
  bodyStartLine: number;
  parseError: string | null;
}

export function parseFrontmatter(content: string): Fm {
  const normalized = content.replace(/^﻿/, "");
  const lines = normalized.split(/\r?\n/);
  if (lines[0] !== "---") {
    return { present: false, data: null, raw: null, startLine: 0, endLine: 0, bodyStartLine: 1, parseError: null };
  }
  let closing = -1;
  for (let i = 1; i < lines.length; i++) {
    if (lines[i] === "---") {
      closing = i;
      break;
    }
  }
  if (closing === -1) {
    return {
      present: true,
      data: null,
      raw: null,
      startLine: 1,
      endLine: 0,
      bodyStartLine: lines.length + 1,
      parseError: "Unterminated frontmatter block (missing closing `---`).",
    };
  }
  const raw = lines.slice(1, closing).join("\n");
  let data: Record<string, unknown> | null = null;
  let parseError: string | null = null;
  try {
    const parsed: unknown = parse(raw);
    if (parsed === null || parsed === undefined) {
      data = {};
    } else if (typeof parsed === "object" && !Array.isArray(parsed)) {
      data = parsed as Record<string, unknown>;
    } else {
      parseError = "Frontmatter must be a YAML mapping.";
    }
  } catch (error) {
    parseError = (error as Error).message;
  }
  return { present: true, data, raw, startLine: 1, endLine: closing + 1, bodyStartLine: closing + 2, parseError };
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** 1-based line of the first raw frontmatter line declaring `key`, else the block start (or 1). */
export function frontmatterKeyLine(fm: Fm, key: string): number {
  if (!fm.raw) return fm.startLine || 1;
  const rawLines = fm.raw.split("\n");
  const pattern = new RegExp(`^\\s*${escapeRegExp(key)}\\s*:`);
  for (let i = 0; i < rawLines.length; i++) {
    if (pattern.test(rawLines[i])) return fm.startLine + 1 + i;
  }
  return fm.startLine || 1;
}
