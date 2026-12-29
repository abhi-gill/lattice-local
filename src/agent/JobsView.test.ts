import { afterEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, tick, unmount } from "svelte";
import JobsView from "./JobsView.svelte";
import { fixtureIO } from "./testing/fixture-vault";
import { jobsSource, type JobsDashboard } from "./jobs/jobs-source";

let app: ReturnType<typeof mount> | undefined;
const openPath = vi.fn();

async function render(entry: unknown) {
  const store = { get: () => entry, refresh: vi.fn() };
  app = mount(JobsView, { target: document.body, props: { services: {} as never, store: store as never, openPath } });
  await tick();
  flushSync();
}
const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;
const qa = (id: string) => [...document.querySelectorAll(`[data-testid="${id}"]`)] as HTMLElement[];
// Fixture job dates are frozen around 2026-10-25; inject a matching clock so overdue/ok
// staleness is deterministic regardless of wall-clock time (mirrors jobs-model.test.ts).
const NOW = new Date("2026-10-25T12:00:00Z");
const load = (): Promise<JobsDashboard> => jobsSource.load(fixtureIO(), undefined, NOW);
const ready = (data: JobsDashboard) => ({ status: "ready", data, updating: false });

afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
  openPath.mockReset();
});

describe("JobsView", () => {
  it("shows job rows with states; never-run is neutral", async () => {
    await render(ready(await load()));
    expect(q("job-slack-sweep")?.dataset.state).toBe("ok");
    expect(q("job-slack-sweep")?.textContent).toContain("source");
    expect(q("job-slack-sweep")?.textContent).toContain("nightly");
    expect(q("job-slack-sweep")?.querySelector("[title='2026-10-25T03:31:00Z']")).not.toBeNull();
    expect(q("job-hygiene-weekly")?.dataset.state).toBe("overdue");
    expect(q("job-ado-sync")?.dataset.state).toBe("never");
    expect(q("job-ado-sync")?.textContent).toContain("never run");
    expect(document.querySelector("[role=alert]")).toBeNull();
  });
  it("groups runs by day and links only linkable paths", async () => {
    await render(ready(await load()));
    expect(qa("run-day").map((e) => e.textContent)).toEqual(["2026-10-25", "2026-10-24", "2026-10-23"]);
    const links = qa("run-path");
    expect(links.map((b) => b.textContent)).toContain("_System/Review/2026-10-24.md");
    links.find((b) => b.textContent === "_System/Review/2026-10-24.md")!.click();
    expect(openPath).toHaveBeenCalledWith("_System/Review/2026-10-24.md");
    expect(links.map((b) => b.textContent)).not.toContain("../outside.md");
    expect(qa("run-path-text").map((b) => b.textContent)).toContain("../outside.md");
    expect(qa("run-path-text").map((b) => b.textContent)).toContain("_System/Review/gone-missing.md");
  });
  it("lists reviews with pending badge only when pending > 0", async () => {
    await render(ready(await load()));
    expect(q("review-2026-10-24")?.textContent).toContain("1 awaiting decision");
    expect(q("review-2026-10-24-2")?.textContent).not.toContain("awaiting decision");
    expect(q("review-2026-10-24")?.textContent).toContain("sources: ");
    q("review-2026-10-24")!.click();
    expect(openPath).toHaveBeenCalledWith("_System/Review/2026-10-24.md");
  });
  it("offers Open definition only and never renders bodies, scope or hostile markup", async () => {
    const data = await load();
    data.jobs[0].lastResult = "<img src=x onerror=alert(1)><script>1</script>";
    await render(ready(data));
    const text = document.body.textContent ?? "";
    expect(text).not.toContain("SENTINEL-JOBBODY");
    expect(text).not.toContain("SCOPE-SENTINEL-DO-NOT-RENDER");
    expect(text).toContain("<img src=x onerror=alert(1)>");
    expect(document.querySelector("img")).toBeNull();
    expect(document.querySelector("script")).toBeNull();
    const btn = [...q("def-hostile-job")!.querySelectorAll("button")];
    expect(btn.map((b) => b.textContent)).toEqual(["Open definition"]);
    btn[0].click();
    expect(openPath).toHaveBeenCalledWith("_System/Jobs/hostile-job.md");
    expect(q("jobs-view")!.querySelectorAll("button").length).toBeGreaterThan(0);
    expect([...document.querySelectorAll("button")].some((b) => /^\s*(run|trigger|run now)\s*$/i.test(b.textContent ?? ""))).toBe(false);
  });
  it("shows empty states, read errors and diagnostics", async () => {
    const empty = { jobs: [], runs: [], runsMessage: "No runs recorded", definitions: [], diagnostics: [], errors: [], reviewMarks: { pending: "[ ]", approved: "[x]", declined: "[-]" }, reviews: [] };
    await render(ready(empty as unknown as JobsDashboard));
    expect(document.body.textContent).toContain("No runs recorded");
    expect(document.body.textContent).toContain("No jobs defined");
    unmount(app!);
    document.body.replaceChildren();
    const data = await load();
    data.errors = [{ section: "runs", message: "could not read" }];
    await render(ready(data));
    expect(q("jobs-error-runs")?.textContent).toBe("Could not read runs");
    expect(q("jobs-problems")?.textContent).toContain("orphan-job: orphan-job");
  });
  it("shows scheduled-task runs with a source badge, status and summary; a URL link is text, never a link", async () => {
    const data = await jobsSource.load(fixtureIO({ manifests: "external" }), undefined, NOW);
    await render(ready(data));
    expect(q("job-inbox-manager")?.dataset.state).toBe("ok");
    expect(q("job-daily-brief")?.dataset.state).toBe("attention");
    const rows = qa("run-row");
    const inbox = rows.find((r) => r.textContent?.includes("2 need a reply"))!;
    expect(inbox.querySelector("[data-testid=run-source]")?.textContent).toBe("scheduled-task");
    expect(inbox.textContent).toContain("ok");
    inbox.querySelector<HTMLElement>("[data-testid=run-link]")!.click();
    expect(openPath).toHaveBeenCalledWith("_System/Review/2026-10-24.md");
    const brief = rows.find((r) => r.textContent?.includes("could not reach the calendar"))!;
    expect(brief.querySelector("[data-testid=run-link]")).toBeNull();
    expect(brief.querySelector("[data-testid=run-link-text]")?.textContent).toBe("https://example.test/runs/daily-brief/41");
    expect(qa("run-source").length).toBeGreaterThan(0);
    // vault-job rows have no badge
    expect(rows.find((r) => r.textContent?.includes("slack-sweep"))!.querySelector("[data-testid=run-source]")).toBeNull();
    expect(document.querySelector("a[href^='javascript:']")).toBeNull();
  });
});
