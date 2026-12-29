import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { loadAgentFixture, type FixtureOpts } from "../testing/fixture-vault";
import { MAX_EXTERNAL_LINES, buildJobsModel } from "./jobs-model";

const now = new Date("2026-10-25T12:00:00Z");

function model(opts: FixtureOpts = {}) {
  const files = loadAgentFixture(opts);
  return buildJobsModel(
    {
      jobsJson: files["_System/jobs.json"] ?? null,
      manifestsJson: files["_System/Runs/manifests.json"] ?? null,
      definitions: Object.entries(files)
        .filter(([p]) => /^_System\/Jobs\/[^/]+\.md$/.test(p))
        .map(([path, text]) => ({ path, text })),
      vaultPaths: Object.keys(files),
      externalRuns: Object.entries(files)
        .filter(([p]) => /^_System\/Runs\/external\/[^/]+\.jsonl$/.test(p))
        .map(([path, text]) => ({ path, text })),
    },
    { now },
  );
}
const job = (m: ReturnType<typeof model>, n: string) => m.jobs.find((j) => j.name === n)!;

describe("buildJobsModel", () => {
  it("extracts jobs, ignores underscore keys, never leaks scope", () => {
    const m = model();
    expect(m.jobs.map((j) => j.name).sort()).toEqual(["ado-sync", "hygiene-weekly", "ondemand-report", "orphan-job", "slack-sweep"]);
    expect(job(m, "slack-sweep")).toMatchObject({ kind: "source", source: "slack-synth", schedule: "nightly", lastStatus: "ok" });
    const json = JSON.stringify(m);
    expect(json).not.toContain("SCOPE-SENTINEL-DO-NOT-RENDER");
    expect(json).not.toContain("_prev_result");
    expect(json).not.toContain("annotation");
    expect(json).not.toContain("synthetic-channel");
  });

  it("derives neutral/ok/overdue/attention states", () => {
    const m = model();
    expect(job(m, "ado-sync").state).toBe("never");
    expect(job(m, "slack-sweep").state).toBe("ok");
    expect(job(m, "hygiene-weekly").state).toBe("overdue");
    expect(job(m, "ondemand-report").state).toBe("never");
    const mk = (schedule: string, last_run: string | null, last_status: string | null) =>
      buildJobsModel(
        { jobsJson: JSON.stringify({ jobs: { a: { schedule, last_run, last_status } } }), manifestsJson: null, definitions: [], vaultPaths: [] },
        { now },
      ).jobs[0].state;
    expect(mk("nightly", "2026-10-23T23:00:00Z", "ok")).toBe("overdue"); // > 36 h
    expect(mk("nightly", "2026-10-24T03:00:00Z", "ok")).toBe("ok");
    expect(mk("weekly", "2026-10-17T11:00:00Z", "ok")).toBe("overdue"); // > 8 d
    expect(mk("nightly", "2026-10-25T03:00:00Z", "failed")).toBe("attention");
    expect(mk("nightly", "2026-10-25T03:00:00Z", "unreachable")).toBe("attention");
    expect(mk("nightly", null, "failed")).toBe("never");
  });

  it("groups runs newest-first by UTC day and validates links", () => {
    const m = model();
    expect(m.runs.map((d) => d.day)).toEqual(["2026-10-25", "2026-10-24", "2026-10-23"]);
    expect(m.runs[0].runs.map((r) => r.at)).toEqual(["2026-10-25T03:31:00Z", "2026-10-25T01:05:00Z"]);
    const all = m.runs.flatMap((d) => d.runs.flatMap((r) => r.paths));
    expect(all.find((p) => p.path === "../outside.md")!.linkable).toBe(false);
    expect(all.find((p) => p.path === "_System/Review/gone-missing.md")!.linkable).toBe(false);
    expect(all.find((p) => p.change === "created" && p.path === "_System/Review/2026-10-24.md")!.linkable).toBe(true);
    const objRename = all.find((p) => p.from === "_System/Review/old.md")!;
    expect(objRename.path).toBe("_System/Review/2026-10-24.md");
    const strRename = all.find((p) => p.from === "_System/Review/a.md")!;
    expect(strRename.path).toBe("_System/Review/b.md");
    expect(strRename.linkable).toBe(false);
  });

  it("lists definitions without bodies and tolerates bad frontmatter", () => {
    const m = model();
    expect(m.definitions.map((d) => d.name).sort()).toEqual(["ado-sync", "hostile-job", "slack-sweep"]);
    expect(m.definitions.find((d) => d.name === "ado-sync")).toMatchObject({ definitionError: true, kind: null });
    expect(m.definitions.find((d) => d.name === "slack-sweep")).toMatchObject({ definitionError: false, schedule: "nightly" });
    const json = JSON.stringify(m);
    expect(json).not.toContain("SENTINEL-JOBBODY");
    expect(json).not.toContain("rm -rf");
  });

  it("reports orphan and definition-without-job diagnostics", () => {
    const m = model();
    expect(m.diagnostics).toContain("orphan-job: orphan-job");
    expect(m.diagnostics).toContain("orphan-job: hygiene-weekly");
    expect(m.diagnostics).toContain("definition-without-job: hostile-job");
    expect(m.diagnostics).not.toContain("orphan-job: slack-sweep");
  });

  it("handles empty/malformed variants and all-null jobs", () => {
    const e = model({ manifests: "empty" });
    expect(e.runs).toEqual([]);
    expect(e.runsMessage).toBe("No runs recorded");
    const bad = model({ manifests: "malformed" });
    expect(bad.errors).toEqual([{ section: "runs", message: "could not read" }]);
    expect(bad.jobs.length).toBe(5);
    expect(bad.definitions.length).toBe(3);
    const n = model({ jobs: "all-null" });
    expect(n.jobs.every((j) => j.state === "never")).toBe(true);
    const badJobs = buildJobsModel({ jobsJson: "{nope", manifestsJson: null, definitions: [], vaultPaths: [] }, { now });
    expect(badJobs.errors[0]).toEqual({ section: "jobs", message: "could not read" });
    expect(() => buildJobsModel({ jobsJson: "[]", manifestsJson: "null", definitions: [], vaultPaths: [] }, { now })).not.toThrow();
  });

  it("carries raw UTC timestamps untouched", () => {
    const m = model();
    expect(job(m, "slack-sweep").lastRun).toBe("2026-10-25T03:31:00Z");
    // 2026-10-23T22:00Z is still 10-23 in UTC grouping (view converts to Central).
    expect(m.runs.find((d) => d.day === "2026-10-23")!.runs.map((r) => r.at)).toContain("2026-10-23T22:00:00Z");
  });
});

describe("external runs (scheduled tasks)", () => {
  const runs = (m: ReturnType<typeof model>) => m.runs.flatMap((d) => d.runs);
  const byJob = (m: ReturnType<typeof model>, name: string) => runs(m).filter((r) => r.job === name);

  it("parses the old manifest exactly as before: same model, byte for byte", () => {
    const golden = readFileSync(join(__dirname, "../../../fixtures/agent-vault-variants/jobs-model.golden.json"), "utf8");
    expect(JSON.stringify(model(), null, 2) + "\n").toBe(golden);
    // and an old-shape run carries none of the new keys
    for (const r of runs(model())) expect(Object.keys(r).sort()).toEqual(["at", "job", "paths"]);
  });

  it("reads scheduled-task entries from manifests.json with status, summary and link", () => {
    const m = model({ manifests: "external" });
    const inbox = byJob(m, "inbox-manager")[0];
    expect(inbox).toMatchObject({
      source: "scheduled-task",
      status: "ok",
      summary: "Synthetic inbox pass: 12 messages triaged, 2 need a reply",
      link: { kind: "vault", value: "_System/Review/2026-10-24.md", linkable: true },
    });
    expect(byJob(m, "daily-brief")[0].link).toEqual({ kind: "url", value: "https://example.test/runs/daily-brief/41", linkable: false });
    // the five vault-job runs are untouched
    expect(byJob(m, "slack-sweep")).toHaveLength(5);
    expect(byJob(m, "slack-sweep").every((r) => r.source === undefined)).toBe(true);
  });

  it("gives a task that is not in jobs.json a row derived from its newest run, with no orphan problem", () => {
    const m = model({ manifests: "external" });
    const inbox = m.jobs.find((j) => j.name === "inbox-manager")!;
    expect(inbox).toMatchObject({
      origin: "scheduled-task",
      kind: "scheduled-task",
      schedule: "daily",
      lastRun: "2026-10-25T09:00:00Z",
      lastStatus: "ok",
      state: "ok",
    });
    expect(m.jobs.find((j) => j.name === "daily-brief")).toMatchObject({ state: "attention", lastStatus: "failed" });
    expect(m.diagnostics.some((d) => d.includes("inbox-manager") || d.includes("daily-brief"))).toBe(false);
    expect(m.jobs.filter((j) => j.origin === undefined).map((j) => j.name)).toEqual(["slack-sweep", "ado-sync", "hygiene-weekly", "ondemand-report", "orphan-job"]);
  });

  it("flags a scheduled task overdue only against a schedule it declared", () => {
    const mk = (entry: Record<string, unknown>, nowIso: string) =>
      buildJobsModel(
        {
          jobsJson: JSON.stringify({ jobs: {} }),
          manifestsJson: JSON.stringify({ runs: [{ job: "t", source: "scheduled-task", at: "2026-10-20T00:00:00Z", status: "ok", ...entry }] }),
          definitions: [],
          vaultPaths: [],
        },
        { now: new Date(nowIso) },
      ).jobs[0].state;
    expect(mk({}, "2026-11-30T00:00:00Z")).toBe("ok"); // no schedule declared: never overdue
    expect(mk({ schedule: "hourly" }, "2026-11-30T00:00:00Z")).toBe("ok"); // unknown schedule word: ignored
    expect(mk({ schedule: "daily" }, "2026-10-21T13:00:00Z")).toBe("overdue"); // > 36 h
    expect(mk({ schedule: "daily" }, "2026-10-21T11:00:00Z")).toBe("ok");
    expect(mk({ schedule: "weekly" }, "2026-10-29T00:00:01Z")).toBe("overdue"); // > 8 d
    expect(mk({ schedule: "daily", status: "failed" }, "2026-10-20T01:00:00Z")).toBe("attention");
  });

  it("does not make a job row for a task that jobs.json already lists", () => {
    const m = buildJobsModel(
      {
        jobsJson: JSON.stringify({ jobs: { t: { schedule: "nightly", last_run: null } } }),
        manifestsJson: JSON.stringify({ runs: [{ job: "t", source: "scheduled-task", at: "2026-10-20T00:00:00Z" }] }),
        definitions: [],
        vaultPaths: [],
      },
      { now },
    );
    expect(m.jobs.map((j) => j.name)).toEqual(["t"]);
    expect(m.jobs[0].origin).toBeUndefined();
    expect(m.runs.flatMap((d) => d.runs)).toHaveLength(1);
  });

  it("reads one file per task from _System/Runs/external/, default source scheduled-task", () => {
    const m = model({ externalRuns: true });
    const inbox = byJob(m, "inbox-manager");
    expect(inbox.map((r) => r.at)).toEqual(["2026-10-24T09:00:00Z", "2026-10-23T09:00:00Z"]);
    expect(inbox.every((r) => r.source === "scheduled-task")).toBe(true);
    expect(byJob(m, "daily-brief")[0]).toMatchObject({ status: "ok", summary: "Synthetic brief sent", link: { kind: "url", linkable: false } });
    expect(m.jobs.find((j) => j.name === "daily-brief")).toMatchObject({ origin: "scheduled-task", state: "ok" });
  });

  it("skips bad lines and a vault-job claim in an external file, and says so", () => {
    const m = model({ externalRuns: true });
    expect(m.diagnostics).toContain("external-runs: _System/Runs/external/inbox-manager.jsonl: 2 lines skipped");
    expect(byJob(m, "inbox-manager").some((r) => r.at === "2026-10-24T10:00:00Z")).toBe(false);
  });

  it("ties each run's job to its file name: a task cannot write a run for another job", () => {
    const m = model({ externalRuns: true });
    // inbox-manager.jsonl holds a line for the vault job slack-sweep: it is not a run of slack-sweep
    expect(m.diagnostics).toContain("external-runs: _System/Runs/external/inbox-manager.jsonl: 1 line for another job skipped");
    expect(byJob(m, "slack-sweep")).toHaveLength(5);
    expect(byJob(m, "slack-sweep").every((r) => r.source === undefined)).toBe(true);
    expect(job(m, "slack-sweep")).toMatchObject({ lastRun: "2026-10-25T03:31:00Z", lastStatus: "ok", state: "ok" });
    // a line for a job named like another file's stem is rejected too, and the matching file still works
    const two = buildJobsModel(
      {
        jobsJson: null,
        manifestsJson: null,
        definitions: [],
        vaultPaths: [],
        externalRuns: [
          { path: "_System/Runs/external/a.jsonl", text: '{"job":"b","at":"2026-10-25T00:00:00Z"}\n{"job":"a","at":"2026-10-25T01:00:00Z"}\n' },
          { path: "_System/Runs/external/b.jsonl", text: '{"job":"b","at":"2026-10-25T02:00:00Z"}\n' },
        ],
      },
      { now },
    );
    expect(two.runs.flatMap((d) => d.runs).map((r) => r.job)).toEqual(["b", "a"]);
    expect(two.diagnostics).toEqual(["external-runs: _System/Runs/external/a.jsonl: 1 line for another job skipped"]);
  });

  it("applies the daily schedule word to external tasks only: a jobs.json daily job is judged as before", () => {
    const m = buildJobsModel(
      { jobsJson: JSON.stringify({ jobs: { j: { schedule: "daily", last_run: "2026-10-20T00:00:00Z", last_status: "ok" } } }), manifestsJson: null, definitions: [], vaultPaths: [] },
      { now },
    );
    expect(m.jobs[0].state).toBe("ok"); // not overdue: jobs.json knows only nightly and weekly
  });

  it("rejects an unknown or non-string source and drops hostile fields", () => {
    const m = model({ manifests: "external" });
    expect(byJob(m, "cron-thing")).toEqual([]);
    expect(byJob(m, "numeric-source")).toEqual([]);
    expect(m.diagnostics).toContain('manifests.json: run skipped, unknown source "cron"');
    expect(m.diagnostics).toContain("manifests.json: run skipped, unknown source \"7\"");
    const hostile = byJob(m, "<script>alert(1)</script>")[0];
    expect(hostile.summary!.length).toBe(500); // capped like every other display string
    expect(hostile.link).toBeUndefined(); // javascript: is dropped
    const paths = hostile.paths.map((p) => [p.path, p.linkable]);
    expect(paths).toEqual([["../../etc/passwd", false], ["/abs/path.md", false]]);
    expect(m.jobs.find((j) => j.name === "<script>alert(1)</script>")!.schedule).toBeNull(); // "hourly" is not a schedule word
    expect(runs(m).some((r) => r.at === "2026-10-25T10:03:00Z")).toBe(false); // no job name: skipped
  });

  it("keeps external runs when manifests.json is unreadable, and reports an unreadable external file", () => {
    const m = buildJobsModel(
      {
        jobsJson: null,
        manifestsJson: "{nope",
        definitions: [],
        vaultPaths: [],
        externalRuns: [
          { path: "_System/Runs/external/a.jsonl", text: '{"job":"a","at":"2026-10-25T00:00:00Z"}\n' },
          { path: "_System/Runs/external/big.jsonl", text: null },
        ],
      },
      { now },
    );
    expect(m.errors).toEqual([{ section: "runs", message: "could not read" }]);
    expect(m.runs.flatMap((d) => d.runs).map((r) => r.job)).toEqual(["a"]);
    expect(m.diagnostics).toContain("external-runs: _System/Runs/external/big.jsonl could not be read");
  });

  it("reads only the newest MAX_EXTERNAL_LINES lines of one file", () => {
    const lines = Array.from({ length: MAX_EXTERNAL_LINES + 5 }, (_, i) => JSON.stringify({ job: "t", at: `2026-10-25T00:00:00Z`, summary: `n${i}` }));
    const m = buildJobsModel(
      { jobsJson: null, manifestsJson: null, definitions: [], vaultPaths: [], externalRuns: [{ path: "_System/Runs/external/t.jsonl", text: lines.join("\n") }] },
      { now },
    );
    const got = m.runs.flatMap((d) => d.runs);
    expect(got).toHaveLength(MAX_EXTERNAL_LINES);
    expect(got.some((r) => r.summary === "n0")).toBe(false);
    expect(got.some((r) => r.summary === `n${MAX_EXTERNAL_LINES + 4}`)).toBe(true);
  });
});
