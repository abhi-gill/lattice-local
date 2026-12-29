import { describe, expect, it } from "vitest";
import { memoryIO } from "../io";
import { fixtureIO, loadAgentFixture } from "../testing/fixture-vault";
import { jobsSource } from "./jobs-source";
import { parseReview } from "./review-model";

const f = loadAgentFixture();
const r1 = () => parseReview("_System/Review/2026-10-24.md", f["_System/Review/2026-10-24.md"]);
const r2 = () => parseReview("_System/Review/2026-10-24-2.md", f["_System/Review/2026-10-24-2.md"]);

describe("parseReview", () => {
  it("takes the date and suffix from the filename", () => {
    expect(r1()).toMatchObject({ date: "2026-10-24", suffix: 1 });
    expect(r2()).toMatchObject({ date: "2026-10-24", suffix: 2 });
  });
  it("counts marks in sections 3 and 4 only", () => {
    expect(r1()).toMatchObject({ pending: 1, approved: 2, declined: 1, needsDecision: true });
    expect(r2()).toMatchObject({ pending: 0, approved: 2, declined: 1, needsDecision: false });
    const x = parseReview("_System/Review/2026-01-01.md", "## 3 · D\n- [X] a\n## 5 · N\n- [ ] ignored\n");
    expect(x).toMatchObject({ pending: 0, approved: 1 });
  });
  it("extracts job blocks and tolerates unbalanced ones", () => {
    expect(r1().blocks.map((b) => b.job)).toEqual(["slack-sweep", "slack-sweep"]);
    expect(r1().blocks[0].text).toContain("Pending synthetic decision A");
    const u = parseReview("_System/Review/2026-01-01.md", "## 3 · D\n<!-- job:a -->\n- [ ] x\n<!-- job:b -->\n- [x] y\n");
    expect(u.blocks.map((b) => b.job)).toEqual(["a", "b"]);
  });
  it("carries frontmatter and flags malformed frontmatter", () => {
    expect(r1()).toMatchObject({ status: "open", sourcesReached: "Slack (synthetic) ok · ADO not run" });
    const bad = parseReview("_System/Review/2026-01-02.md", "---\nstatus: [oops\n---\n## 3 · D\n- [ ] p\n");
    expect(bad.error).toBe(true);
    expect(bad.date).toBe("2026-01-02");
  });
  it("keeps SENTINEL-REVIEW as text and has no link field", () => {
    const s = parseReview("_System/Review/2026-10-24.md", f["_System/Review/2026-10-24.md"] + "\n<!-- job:z -->\nSENTINEL-REVIEW https://example.invalid/x\n<!-- /job:z -->\n");
    const b = s.blocks.find((x) => x.job === "z")!;
    expect(b.text).toContain("https://example.invalid/x");
    expect(Object.keys(b).sort()).toEqual(["job", "text"]);
    expect(JSON.stringify(s)).not.toMatch(/"(href|url|link)"/);
  });
});

describe("jobsSource", () => {
  it("is interested in the four inputs only", () => {
    for (const p of ["_System/jobs.json", "_System/Runs/manifests.json", "_System/Jobs/a.md", "_System/Review/2026-10-24.md"])
      expect(jobsSource.interested(p)).toBe(true);
    for (const p of ["_System/other.json", "PM/a.md", "_System/Jobs/sub/a.md"]) expect(jobsSource.interested(p)).toBe(false);
    expect(jobsSource.id).toBe("jobs");
  });
  it("is interested in external run files, one level deep, .jsonl only", () => {
    expect(jobsSource.interested("_System/Runs/external/inbox-manager.jsonl")).toBe(true);
    for (const p of ["_System/Runs/external/a/b.jsonl", "_System/Runs/external/a.json", "_System/Runs/external/a.md", "_System/Runs/other/a.jsonl"])
      expect(jobsSource.interested(p)).toBe(false);
  });
  it("loads a dashboard with newest-first reviews", async () => {
    const d = await jobsSource.load(fixtureIO(), undefined);
    expect(d.reviews.map((r) => r.path)).toEqual(["_System/Review/2026-10-24-2.md", "_System/Review/2026-10-24.md"]);
    expect(d.jobs.length).toBe(5);
    expect(d.runs.length).toBeGreaterThan(0);
  });
  it("keeps fresh external runs when manifests.json is unreadable, instead of swapping the previous run list over them", async () => {
    const prev = await jobsSource.load(fixtureIO(), undefined);
    expect(prev.runs.length).toBeGreaterThan(0);
    const broken = fixtureIO({ manifests: "malformed", externalRuns: true });
    const d = await jobsSource.load(broken, prev);
    expect(d.errors).toContainEqual({ section: "runs", message: "could not read" });
    expect(d.runs.flatMap((r) => r.runs).map((r) => r.job).sort()).toEqual(["daily-brief", "inbox-manager", "inbox-manager"]);
    // with no external runs at all, the previous list is still kept
    const d2 = await jobsSource.load(fixtureIO({ manifests: "malformed" }), prev);
    expect(d2.runs).toEqual(prev.runs);
  });
  it("tolerates missing files and over-cap inputs", async () => {
    const empty = await jobsSource.load(memoryIO({}), undefined);
    expect(empty).toMatchObject({ jobs: [], reviews: [], errors: [] });
    const big = "x".repeat(2 * 1024 * 1024 + 1);
    const d = await jobsSource.load(
      memoryIO({ "_System/jobs.json": big, "_System/Review/2026-01-01.md": big, "_System/Jobs/a.md": big }),
      undefined,
    );
    expect(d.errors.map((e) => e.section)).toContain("jobs");
    expect(d.reviews[0].error).toBe(true);
    expect(d.definitions[0].definitionError).toBe(true);
  });
});
