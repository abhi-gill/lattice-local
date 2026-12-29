// Pure review-note parser (AGNT-02). The display date comes from the FILENAME (Central), never from timestamps.
// Block text is carried as plain text only; the model has no link fields.
import { parseFrontmatter } from "../frontmatter";
import { DEFAULT_MARKS, MAX_DISPLAY } from "./jobs-model";

export interface ReviewBlock {
  job: string;
  text: string;
}

export interface ReviewSummary {
  path: string;
  /** YYYY-MM-DD from the filename, or null when the name does not match. */
  date: string | null;
  /** Same-day ordering suffix (`-2` -> 2); 1 when absent. */
  suffix: number;
  status: string | null;
  open: string | null;
  applied: string | null;
  sourcesReached: string | null;
  pending: number;
  approved: number;
  declined: number;
  needsDecision: boolean;
  blocks: ReviewBlock[];
  error?: boolean;
}

export interface ReviewMarks {
  pending: string;
  approved: string;
  declined: string;
}

const NAME_RE = /(\d{4}-\d{2}-\d{2})(?:-(\d+))?\.md$/;
const OPEN_RE = /^\s*<!--\s*job:([^\s>]+)\s*-->\s*$/;
const CLOSE_RE = /^\s*<!--\s*\/job:([^\s>]+)\s*-->\s*$/;
const MARK_RE = /^\s*[-*+]\s+(\[[^\]]\])/;

function clamp(v: unknown): string | null {
  if (typeof v === "string") return v.length > MAX_DISPLAY ? v.slice(0, MAX_DISPLAY) : v;
  if (typeof v === "number" || typeof v === "boolean") return String(v);
  return null;
}

function clampText(s: string): string {
  return s.length > MAX_DISPLAY ? s.slice(0, MAX_DISPLAY) : s;
}

export function parseReview(path: string, text: string, marks: ReviewMarks = DEFAULT_MARKS): ReviewSummary {
  const nm = NAME_RE.exec(path);
  const out: ReviewSummary = {
    path,
    date: nm ? nm[1] : null,
    suffix: nm && nm[2] ? Number(nm[2]) : 1,
    status: null,
    open: null,
    applied: null,
    sourcesReached: null,
    pending: 0,
    approved: 0,
    declined: 0,
    needsDecision: false,
    blocks: [],
  };

  const fm = parseFrontmatter(text);
  if (fm.parseError !== null) out.error = true;
  else if (fm.data) {
    out.status = clamp(fm.data.status);
    out.open = clamp(fm.data.open);
    out.applied = clamp(fm.data.applied);
    out.sourcesReached = clamp(fm.data.sources_reached);
  }

  const lines = text.split(/\r?\n/);
  const start = fm.parseError === null && fm.present ? Math.max(0, fm.bodyStartLine - 1) : 0;
  let counting = false;
  let cur: { job: string; lines: string[] } | null = null;
  const flush = () => {
    if (cur) out.blocks.push({ job: clampText(cur.job), text: clampText(cur.lines.join("\n").trim()) });
    cur = null;
  };
  for (let i = start; i < lines.length; i++) {
    const line = lines[i];
    const h = /^##\s+(.*)$/.exec(line);
    if (h) {
      counting = /^[34]/.test(h[1].trim());
    }
    const open = OPEN_RE.exec(line);
    if (open) {
      flush(); // unbalanced previous block: keep what we have
      cur = { job: open[1], lines: [] };
      continue;
    }
    if (CLOSE_RE.test(line)) {
      flush();
      continue;
    }
    if (cur) (cur as { lines: string[] }).lines.push(line);
    if (counting) {
      const m = MARK_RE.exec(line);
      if (m) {
        const mark = m[1];
        if (mark === marks.pending) out.pending++;
        else if (mark.toLowerCase() === marks.approved.toLowerCase()) out.approved++;
        else if (mark === marks.declined) out.declined++;
      }
    }
  }
  flush();
  out.needsDecision = out.pending > 0;
  return out;
}

/** Newest first: date desc, then higher suffix first; undated names sort last. */
export function sortReviews(list: ReviewSummary[]): ReviewSummary[] {
  return [...list].sort((a, b) => {
    const da = a.date ?? "";
    const db = b.date ?? "";
    if (da !== db) return da < db ? 1 : -1;
    if (a.suffix !== b.suffix) return b.suffix - a.suffix;
    return a.path < b.path ? -1 : 1;
  });
}
