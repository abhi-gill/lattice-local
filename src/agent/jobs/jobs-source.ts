// AgentSource for the Jobs dashboard: reads jobs.json, manifests.json, external run files, job definitions and review notes
// through the read-only IO seam. Registered by the view plan (06-06), not here.
import type { AgentIO } from "../io";
import type { AgentSource } from "../store.svelte";
import { buildJobsModel, type JobsModel } from "./jobs-model";
import { parseReview, sortReviews, type ReviewSummary } from "./review-model";

export const MAX_BYTES = 2 * 1024 * 1024;
const JOBS_JSON = "_System/jobs.json";
const MANIFESTS = "_System/Runs/manifests.json";

export type JobsDashboard = JobsModel & { reviews: ReviewSummary[] };

const isDef = (p: string) => /^_System\/Jobs\/[^/]+\.md$/.test(p);
const isReview = (p: string) => /^_System\/Review\/[^/]+\.md$/.test(p);
const isExternal = (p: string) => /^_System\/Runs\/external\/[^/]+\.jsonl$/.test(p);

export function isJobsPath(p: string): boolean {
  return p === JOBS_JSON || p === MANIFESTS || isDef(p) || isReview(p) || isExternal(p);
}

async function capped(io: AgentIO, path: string): Promise<{ text: string | null; over: boolean }> {
  const text = await io.read(path);
  if (text !== null && text.length > MAX_BYTES) return { text: null, over: true };
  return { text, over: false };
}

export const jobsSource: AgentSource<JobsDashboard> = {
  id: "jobs",
  interested: isJobsPath,
  // `now` is an injectable clock (default: real time) so staleness/overdue can be tested
  // deterministically, mirroring runLintState's content-stale seam.
  async load(io: AgentIO, prev?: JobsDashboard, now: Date = new Date()): Promise<JobsDashboard> {
    const paths = io.list();
    const jobs = await capped(io, JOBS_JSON);
    const man = await capped(io, MANIFESTS);
    const definitions: { path: string; text: string }[] = [];
    for (const path of paths.filter(isDef)) {
      const d = await capped(io, path);
      if (d.text !== null) definitions.push({ path, text: d.text });
      else if (d.over) definitions.push({ path, text: "" }); // surfaces as a definition error row
    }
    const externalRuns: { path: string; text: string | null }[] = [];
    for (const path of paths.filter(isExternal)) {
      const e = await capped(io, path);
      if (e.text !== null) externalRuns.push({ path, text: e.text });
      else if (e.over) externalRuns.push({ path, text: null }); // surfaces as an "could not be read" problem
    }
    // Over-cap JSON becomes an unparseable string so the model reports "could not read".
    const model = buildJobsModel(
      {
        jobsJson: jobs.over ? "" : jobs.text,
        manifestsJson: man.over ? "" : man.text,
        definitions,
        vaultPaths: paths,
        externalRuns,
      },
      { now },
    );
    const reviews: ReviewSummary[] = [];
    for (const path of paths.filter(isReview)) {
      const r = await capped(io, path);
      if (r.over) {
        reviews.push({ ...parseReview(path, "", model.reviewMarks), error: true });
      } else if (r.text !== null) reviews.push(parseReview(path, r.text, model.reviewMarks));
    }
    const out: JobsDashboard = { ...model, reviews: sortReviews(reviews) };
    // Keep the last good data for a section that could not be read (the error row is still reported).
    if (prev) {
      const bad = new Set(out.errors.map((e) => e.section));
      if (bad.has("jobs")) out.jobs = prev.jobs;
      // External runs are read from their own files, so when manifests.json is unreadable but fresh external runs
      // exist, keep those instead of swapping the previous run list back in over them.
      if (bad.has("runs") && out.runs.length === 0) {
        out.runs = prev.runs;
        out.runsMessage = prev.runsMessage;
      }
      if (bad.has("defs")) out.definitions = prev.definitions;
    }
    return out;
  },
};
