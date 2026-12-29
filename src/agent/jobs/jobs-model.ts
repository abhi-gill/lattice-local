// Pure, tolerant parsers for the Jobs dashboard (AGNT-02): jobs.json, Runs/manifests.json, Jobs/*.md definitions.
// Security: only allow-listed fields are copied out (never spread raw JSON), so sources.*.scope and
// underscore-prefixed annotation keys cannot leak. Definition bodies are never read into the model.
import { isValidVaultPath } from "../../model/Vault";
import { parseFrontmatter } from "../frontmatter";

/** Default cadence thresholds (assumption A2): nightly > 36 h, weekly > 8 d is overdue. */
export const NIGHTLY_OVERDUE_MS = 36 * 3600 * 1000;
export const WEEKLY_OVERDUE_MS = 8 * 24 * 3600 * 1000;
export const MAX_DISPLAY = 500;
export const NO_RUNS_MESSAGE = "No runs recorded";
export const READ_ERROR = "could not read";

export type JobState = "never" | "ok" | "overdue" | "attention";

export interface JobRow {
  /** Set only on a row derived from external runs (no entry in jobs.json). */
  origin?: "scheduled-task";
  name: string;
  kind: string | null;
  source: string | null;
  schedule: string | null;
  lastRun: string | null;
  lastStatus: string | null;
  lastResult: string | null;
  state: JobState;
}

export interface RunPath {
  change: "created" | "modified" | "renamed";
  path: string;
  /** Only for renames: the previous path (plain text, never linked). */
  from?: string;
  linkable: boolean;
}

/** Where a run came from. A run with no `source` is a vault job (the default; the key is then absent). */
export type RunSource = "vault-job" | "scheduled-task";

export interface RunLink {
  /** A vault-relative path (opens in Obsidian when it is a known file) or an http(s) URL (shown as text, never linked). */
  value: string;
  kind: "vault" | "url";
  linkable: boolean;
}

export interface RunRow {
  job: string;
  /** Raw UTC timestamp string; the view formats it. */
  at: string;
  paths: RunPath[];
  /** Present only for external runs (`"scheduled-task"`); a vault job's row has no such key. */
  source?: Exclude<RunSource, "vault-job">;
  status?: string;
  summary?: string;
  link?: RunLink;
}

export interface RunDay {
  /** UTC calendar day (YYYY-MM-DD) taken from the raw timestamp. */
  day: string;
  runs: RunRow[];
}

export interface DefRow {
  name: string;
  path: string;
  kind: string | null;
  source: string | null;
  schedule: string | null;
  status: string | null;
  definitionError: boolean;
}

export interface JobsModel {
  jobs: JobRow[];
  runs: RunDay[];
  runsMessage: string | null;
  definitions: DefRow[];
  diagnostics: string[];
  errors: { section: "jobs" | "runs" | "defs"; message: string }[];
  /** Review marks convention from jobs.json (allow-listed, clamped). */
  reviewMarks: { pending: string; approved: string; declined: string };
}

export interface JobsInputs {
  jobsJson: string | null;
  manifestsJson: string | null;
  definitions: { path: string; text: string }[];
  vaultPaths: string[];
  /** `_System/Runs/external/*.jsonl`: one run entry per line, written by one scheduled task per file. `text: null` = unreadable. */
  externalRuns?: { path: string; text: string | null }[];
}

export const DEFAULT_MARKS = { pending: "[ ]", approved: "[x]", declined: "[-]" };

function clamp(v: unknown): string | null {
  if (typeof v === "string") return v.length > MAX_DISPLAY ? v.slice(0, MAX_DISPLAY) : v;
  if (typeof v === "number" || typeof v === "boolean") return String(v);
  return null;
}

function isObj(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function parseJson(text: string | null): { ok: true; value: unknown } | { ok: false } {
  if (text === null) return { ok: true, value: null };
  try {
    return { ok: true, value: JSON.parse(text) };
  } catch {
    return { ok: false };
  }
}

function jobState(schedule: string | null, lastRun: string | null, lastStatus: string | null, now: Date): JobState {
  if (lastRun === null) return "never";
  if (lastStatus !== null && lastStatus !== "ok") return "attention";
  const t = Date.parse(lastRun);
  if (Number.isNaN(t)) return "attention";
  const age = now.getTime() - t;
  if (schedule === "nightly" && age > NIGHTLY_OVERDUE_MS) return "overdue";
  if (schedule === "weekly" && age > WEEKLY_OVERDUE_MS) return "overdue";
  return "ok";
}

function buildJobs(root: unknown, now: Date): JobRow[] {
  if (!isObj(root) || !isObj(root.jobs)) return [];
  const rows: JobRow[] = [];
  for (const key of Object.keys(root.jobs)) {
    if (key.startsWith("_")) continue;
    const j = root.jobs[key];
    if (!isObj(j)) continue;
    const schedule = clamp(j.schedule);
    const lastRun = clamp(j.last_run);
    const lastStatus = clamp(j.last_status);
    rows.push({
      name: clamp(key) ?? key,
      kind: clamp(j.kind),
      source: clamp(j.source),
      schedule,
      lastRun,
      lastStatus,
      lastResult: clamp(j.last_result),
      state: jobState(schedule, lastRun, lastStatus, now),
    });
  }
  return rows;
}

function buildMarks(root: unknown): JobsModel["reviewMarks"] {
  const out = { ...DEFAULT_MARKS };
  if (isObj(root) && isObj(root.review_marks)) {
    const m = root.review_marks;
    for (const k of ["pending", "approved", "declined"] as const) {
      const v = m[k];
      if (typeof v === "string" && v.length > 0 && v.length <= 8) out[k] = v;
    }
  }
  return out;
}

function runPath(change: RunPath["change"], path: string, known: Set<string>, from?: string): RunPath {
  const p: RunPath = { change, path: clamp(path) ?? "", linkable: isValidVaultPath(path) && known.has(path) };
  if (from !== undefined) p.from = clamp(from) ?? "";
  return p;
}

export const EXTERNAL_DIR = "_System/Runs/external/";
/** Newest lines read from one external run file; older lines are ignored so a long log stays cheap. */
export const MAX_EXTERNAL_LINES = 2000;

interface ParsedRun {
  row: RunRow;
  t: number;
  /** The task's declared schedule (external runs only; used to derive its job row). */
  schedule: string | null;
}

const EXTERNAL_SCHEDULES = new Set(["daily", "nightly", "weekly"]);

function runLink(v: unknown, known: Set<string>): RunLink | undefined {
  if (typeof v !== "string" || v === "") return undefined;
  if (/^https?:\/\/[^\s]+$/i.test(v)) return { value: clamp(v) ?? "", kind: "url", linkable: false };
  if (/^[a-z][a-z0-9+.-]*:/i.test(v)) return undefined; // any other scheme (javascript:, file:, data:) is not a vault path
  if (isValidVaultPath(v)) return { value: clamp(v) ?? "", kind: "vault", linkable: known.has(v) };
  return undefined; // javascript:, file:, absolute or escaping paths: dropped
}

/**
 * One run entry. `fallback` is the source an entry without a `source` key gets (vault-job in manifests.json,
 * scheduled-task in an external file). Returns null for an entry that is not an object or lacks job/at (skipped
 * silently, as before) and `{ rejected }` for an entry whose `source` is not allowed here.
 */
function parseRun(r: unknown, known: Set<string>, fallback: RunSource): ParsedRun | { rejected: string } | null {
  if (!isObj(r)) return null;
  const at = clamp(r.at);
  const job = clamp(r.job);
  if (at === null || job === null) return null;
  let source: RunSource = fallback;
  if (r.source !== undefined) {
    if (r.source !== "vault-job" && r.source !== "scheduled-task") return { rejected: `unknown source ${JSON.stringify(clamp(r.source))}` };
    source = r.source;
  }
  if (fallback === "scheduled-task" && source !== "scheduled-task") return { rejected: "an external run file may only hold scheduled-task runs" };
  const paths: RunPath[] = [];
  for (const change of ["created", "modified", "renamed"] as const) {
    const list = r[change];
    if (!Array.isArray(list)) continue;
    for (const e of list) {
      if (typeof e === "string") {
        if (change === "renamed" && e.includes(" -> ")) {
          const [from, to] = e.split(" -> ", 2);
          paths.push(runPath(change, to, known, from));
        } else paths.push(runPath(change, e, known));
      } else if (isObj(e) && change === "renamed" && typeof e.to === "string") {
        paths.push(runPath(change, e.to, known, typeof e.from === "string" ? e.from : ""));
      }
    }
  }
  const row: RunRow = { job, at, paths };
  let schedule: string | null = null;
  if (source === "scheduled-task") {
    row.source = "scheduled-task";
    const status = clamp(r.status);
    const summary = clamp(r.summary);
    const link = runLink(r.link, known);
    if (status !== null) row.status = status;
    if (summary !== null) row.summary = summary;
    if (link) row.link = link;
    const sch = typeof r.schedule === "string" ? r.schedule : null;
    schedule = sch !== null && EXTERNAL_SCHEDULES.has(sch) ? sch : null;
  }
  const t = Date.parse(at);
  return { row, t: Number.isNaN(t) ? -Infinity : t, schedule };
}

function parsedRuns(root: unknown, known: Set<string>): { parsed: ParsedRun[]; rejected: string[] } {
  const parsed: ParsedRun[] = [];
  const rejected: string[] = [];
  if (!isObj(root) || !Array.isArray(root.runs)) return { parsed, rejected };
  for (const r of root.runs) {
    const p = parseRun(r, known, "vault-job");
    if (p === null) continue;
    if ("rejected" in p) rejected.push(`manifests.json: run skipped, ${p.rejected}`);
    else parsed.push(p);
  }
  return { parsed, rejected };
}

function parsedExternal(files: { path: string; text: string | null }[], known: Set<string>): { parsed: ParsedRun[]; notes: string[] } {
  const parsed: ParsedRun[] = [];
  const notes: string[] = [];
  for (const f of files) {
    if (f.text === null) {
      notes.push(`external-runs: ${clamp(f.path)} could not be read`);
      continue;
    }
    const lines = f.text.split(/\r?\n/).filter((l) => l.trim() !== "");
    // One file per task: a run must name the job its file is called after, so a task cannot write a run for another
    // task or for a vault job (`inbox-manager.jsonl` can only hold runs of `inbox-manager`).
    const stem = f.path.slice(f.path.lastIndexOf("/") + 1).replace(/\.jsonl$/, "");
    let skipped = 0;
    let foreign = 0;
    for (const line of lines.slice(-MAX_EXTERNAL_LINES)) {
      let value: unknown;
      try {
        value = JSON.parse(line);
      } catch {
        skipped++;
        continue;
      }
      const p = parseRun(value, known, "scheduled-task");
      if (p === null || "rejected" in p) skipped++;
      else if (p.row.job !== stem) foreign++;
      else parsed.push(p);
    }
    if (foreign > 0) notes.push(`external-runs: ${clamp(f.path)}: ${foreign} line${foreign === 1 ? "" : "s"} for another job skipped`);
    if (skipped > 0) notes.push(`external-runs: ${clamp(f.path)}: ${skipped} line${skipped === 1 ? "" : "s"} skipped`);
  }
  return { parsed, notes };
}

function sortRuns(all: ParsedRun[]): RunRow[] {
  return all
    .map((p, i) => ({ p, i }))
    .sort((a, b) => b.p.t - a.p.t || a.i - b.i)
    .map((x) => x.p.row);
}

/** A job row for each scheduled task that jobs.json does not list, derived from its newest run. */
function externalJobs(all: ParsedRun[], listed: Set<string>, now: Date): JobRow[] {
  const newest = new Map<string, ParsedRun>();
  for (const p of all) {
    if (p.row.source !== "scheduled-task" || listed.has(p.row.job)) continue;
    const cur = newest.get(p.row.job);
    if (!cur || p.t > cur.t) newest.set(p.row.job, p);
  }
  return [...newest.values()].map((p) => ({
    origin: "scheduled-task" as const,
    name: p.row.job,
    kind: "scheduled-task",
    source: null,
    schedule: p.schedule,
    lastRun: p.row.at,
    lastStatus: p.row.status ?? null,
    lastResult: p.row.summary ?? null,
    // No declared schedule means no overdue check: an external task is never flagged for a cadence nobody stated.
    // `daily` is an external-task word only: it uses the nightly threshold here, and a jobs.json "daily" stays as it was.
    state: jobState(p.schedule === "daily" ? "nightly" : p.schedule, p.row.at, p.row.status ?? null, now),
  }));
}

function groupByDay(runs: RunRow[]): RunDay[] {
  const days: RunDay[] = [];
  for (const run of runs) {
    const day = /^\d{4}-\d{2}-\d{2}/.test(run.at) ? run.at.slice(0, 10) : "unknown";
    const last = days[days.length - 1];
    if (last && last.day === day) last.runs.push(run);
    else days.push({ day, runs: [run] });
  }
  return days;
}

function baseName(path: string): string {
  const file = path.slice(path.lastIndexOf("/") + 1);
  return file.replace(/\.md$/i, "");
}

function buildDefs(defs: { path: string; text: string }[]): DefRow[] {
  const rows: DefRow[] = [];
  for (const d of defs) {
    const name = baseName(d.path);
    if (name === "_Common") continue;
    const fm = parseFrontmatter(d.text);
    if (fm.parseError !== null || !fm.present || fm.data === null) {
      rows.push({ name, path: d.path, kind: null, source: null, schedule: null, status: null, definitionError: true });
      continue;
    }
    if (fm.data.type === "system") continue;
    rows.push({
      name,
      path: d.path,
      kind: clamp(fm.data.kind),
      source: clamp(fm.data.source),
      schedule: clamp(fm.data.schedule),
      status: clamp(fm.data.status),
      definitionError: false,
    });
  }
  return rows;
}

export function buildJobsModel(inputs: JobsInputs, opts: { now: Date }): JobsModel {
  const errors: JobsModel["errors"] = [];
  const known = new Set(inputs.vaultPaths);

  let jobs: JobRow[] = [];
  let reviewMarks = { ...DEFAULT_MARKS };
  const jj = parseJson(inputs.jobsJson);
  if (jj.ok) {
    jobs = buildJobs(jj.value, opts.now);
    reviewMarks = buildMarks(jj.value);
  } else errors.push({ section: "jobs", message: READ_ERROR });

  let runs: RunDay[] = [];
  let runsMessage: string | null = null;
  const mj = parseJson(inputs.manifestsJson);
  const runNotes: string[] = [];
  let allRuns: ParsedRun[] = [];
  if (mj.ok) {
    const fromManifest = parsedRuns(mj.value, known);
    runNotes.push(...fromManifest.rejected);
    allRuns = fromManifest.parsed;
  } else errors.push({ section: "runs", message: READ_ERROR });
  // External runs live beside the manifest (one file per scheduled task), so a bad manifest does not hide them.
  const ext = parsedExternal(inputs.externalRuns ?? [], known);
  runNotes.push(...ext.notes);
  allRuns = [...allRuns, ...ext.parsed];
  if (mj.ok || ext.parsed.length > 0) {
    runs = groupByDay(sortRuns(allRuns));
    if (runs.length === 0) runsMessage = NO_RUNS_MESSAGE;
  }

  let definitions: DefRow[] = [];
  try {
    definitions = buildDefs(inputs.definitions);
  } catch {
    errors.push({ section: "defs", message: READ_ERROR });
  }

  const diagnostics: string[] = [];
  if (jj.ok) {
    const defNames = new Set(definitions.map((d) => d.name));
    const jobNames = new Set(jobs.map((j) => j.name));
    for (const j of jobs) if (!defNames.has(j.name)) diagnostics.push(`orphan-job: ${j.name}`);
    for (const d of definitions) if (!jobNames.has(d.name)) diagnostics.push(`definition-without-job: ${d.name}`);
  }

  // Rows for scheduled tasks come after the orphan check above: they have no definition by design.
  const listed = new Set(jobs.map((j) => j.name));
  const external = externalJobs(allRuns, listed, opts.now);
  diagnostics.push(...runNotes);
  return { jobs: [...jobs, ...external], runs, runsMessage, definitions, diagnostics, errors, reviewMarks };
}
