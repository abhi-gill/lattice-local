import { describe, expect, it } from "vitest";
import { memoryIO, type AgentIO } from "../io";
import { fixtureIO } from "../testing/fixture-vault";
import { lintSource, runLintState } from "./lint-source";
import { loadLintInput } from "./load-bundle";

const NOW = new Date("2026-10-25T12:00:00Z");

describe("loadLintInput", () => {
  it("selects bundle files, caps in-flight reads at 8 and yields", async () => {
    const files: Record<string, string> = { "node_modules/x.md": "x", ".hid/y.md": "y", "a.txt": "t" };
    for (let i = 0; i < 60; i++) files[`n${i}.md`] = `# ${i}`;
    let inflight = 0;
    let max = 0;
    const base = memoryIO(files);
    const io: AgentIO = {
      list: base.list,
      read: async (p) => {
        inflight++;
        max = Math.max(max, inflight);
        await new Promise((r) => setTimeout(r, 1));
        inflight--;
        return base.read(p);
      },
    };
    let ticks = 0;
    const timer = setInterval(() => ticks++, 0);
    const out = await loadLintInput(io, NOW);
    clearInterval(timer);
    expect(out.files).toHaveLength(60);
    expect(out.files.some((f) => f.relPath.startsWith("node_modules") || f.relPath.startsWith(".hid"))).toBe(false);
    expect(max).toBeLessThanOrEqual(8);
    expect(max).toBeGreaterThan(1);
    expect(ticks).toBeGreaterThan(0);
  });

  it("counts unreadable (non-UTF-8) files and omits them", async () => {
    const base = memoryIO({ "a.md": "# a", "b.md": "# b" });
    const io: AgentIO = { list: base.list, read: async (p) => (p === "b.md" ? null : base.read(p)) };
    const out = await loadLintInput(io, NOW);
    expect(out.skippedNotUtf8).toBe(1);
    expect(out.files.map((f) => f.relPath)).toEqual(["a.md"]);
  });

  it("reads rc and jobs.json by explicit path; absent -> null", async () => {
    const reads: string[] = [];
    const base = memoryIO({ "a.md": "# a", ".okflintrc.json": '{"exclude":["a.md"]}' });
    const io: AgentIO = { list: base.list, read: async (p) => (reads.push(p), base.read(p)) };
    const out = await loadLintInput(io, NOW);
    expect(reads).toContain(".okflintrc.json");
    expect(reads).toContain("_System/jobs.json");
    expect(out.okfLintRc).toContain("exclude");
    expect(out.jobsJson).toBeNull();
    expect(out.files).toEqual([{ relPath: "a.md", content: "" }]); // excluded by rc: counted, never read
    expect(reads).not.toContain("a.md");
  });
});

describe("lint source", () => {
  it("is interested in md, jobs.json and rc; load() is lazy and marks stale after a run", async () => {
    expect(lintSource.interested("x/y.md")).toBe(true);
    expect(lintSource.interested("_System/jobs.json")).toBe(true);
    expect(lintSource.interested(".okflintrc.json")).toBe(true);
    expect(lintSource.interested("img.png")).toBe(false);
    const io = memoryIO({});
    const first = await lintSource.load(io, undefined);
    expect(first).toEqual({ result: null, ranAt: null, stale: false });
    const ran = await runLintState(fixtureIO(), NOW);
    expect(ran.stale).toBe(false);
    expect(ran.ranAt).toBe(NOW.getTime());
    expect((await lintSource.load(io, ran)).stale).toBe(true);
  });

  it("turns config errors into the oracle message only", async () => {
    const st = await runLintState(memoryIO({ ".okflintrc.json": "{ nope" }), NOW);
    expect(st.result).toBeNull();
    expect(st.error).toMatch(/^Could not parse \.okflintrc\.json: /);
    expect(st.error).not.toContain("\n    at ");
  });

  it("lints the agent fixture: excludes PM/ and _System/Runs/, flags ado-sync frontmatter", async () => {
    const st = await runLintState(fixtureIO(), NOW);
    const r = st.result!;
    expect(r.excluded).toBeGreaterThan(0);
    expect(r.diagnostics.some((d) => d.filePath.startsWith("PM/"))).toBe(false);
    expect(r.diagnostics.some((d) => d.filePath.startsWith("_System/Runs/"))).toBe(false);
    const d = r.diagnostics.find((x) => x.ruleId === "frontmatter-parseable");
    expect(d?.filePath).toBe("_System/Jobs/ado-sync.md");
    expect(d?.message.startsWith("Frontmatter could not be parsed as YAML:")).toBe(true);
    expect(r.errorCount).toBe(1);
    expect(r.skippedNotUtf8).toBe(0);
  });
});
