import { describe, expect, it } from "vitest";
import { loadAgentFixture, fixtureIO } from "../testing/fixture-vault";
import { buildBoardModel } from "./pm-model";
import { boardSource } from "./pm-source";

const today = new Date(2026, 9, 25);
const files = () =>
  Object.entries(loadAgentFixture())
    .filter(([p]) => p.endsWith(".md"))
    .map(([path, text]) => ({ path, text }));
const alpha = () => buildBoardModel(files(), { today }).projects.find((p) => p.id === "alpha-board")!;
const t = (id: string, path?: string) => alpha().tickets.find((x) => x.id === id && (!path || x.path.includes(path)))!;

describe("buildBoardModel", () => {
  it("discovers boards by pm-project", () => {
    const ids = buildBoardModel(files(), { today }).projects.map((p) => p.id);
    expect(ids).toContain("alpha-board");
    expect(ids).toContain("empty-board");
    expect(ids).not.toContain("not-a-board");
  });
  it("keys tickets by frontmatter id, coerced to string", () => {
    expect(t("T-008").path).toContain("renamed-by-plugin");
    const m = buildBoardModel(
      [
        { path: "X/_project.md", text: "---\npm-project: true\nid: x\n---\n" },
        { path: "X/_tasks/a.md", text: "---\npm-task: true\nid: 42\nstatus: todo\n---\n" },
      ],
      { today },
    );
    expect(m.projects[0].tickets[0].id).toBe("42");
  });
  it("orders columns and puts unknown statuses in Other", () => {
    const cols = alpha().columns.map((c) => c.status);
    expect(cols).toEqual(["todo", "in-progress", "done", "other"]);
    expect(alpha().columns.at(-1)!.tickets.map((x) => x.id)).toEqual(["T-006"]);
    expect(alpha().columns.at(-1)!.label).toBe("Other");
  });
  it("derives blocked and unknown deps", () => {
    expect(t("T-003").blocked).toBe(true);
    expect(t("T-002", "t-002").blocked).toBe(false);
    expect(t("T-008").unknownDeps).toEqual(["T-999"]);
    expect(t("T-008").blocked).toBe(false);
  });
  it("derives gated, delegated, overdue", () => {
    expect(t("T-004").gated).toBe(true);
    expect(t("T-004").gate).toBe("Waiting on synthetic vendor");
    expect(t("T-005").delegated).toBe(true);
    expect(t("T-005").logTail.length).toBe(500);
    expect(t("T-002", "t-002").overdue).toBe(true);
    expect(t("T-001").overdue).toBe(false);
    expect(t("T-007").type).toBe("milestone");
  });
  it("flags duplicate ids and malformed tickets", () => {
    const m = buildBoardModel(files(), { today });
    expect(m.warnings.some((w) => w.includes("duplicate id"))).toBe(true);
    expect(m.projects.find((p) => p.id === "alpha-board")!.tickets.filter((x) => x.id === "T-002")).toHaveLength(2);
    expect(m.errorRows.some((e) => e.path.endsWith("malformed.md"))).toBe(true);
  });
  it("computes progress and caps size", () => {
    expect(alpha().progress).toEqual({ done: 1, total: alpha().tickets.length });
    const m = buildBoardModel(files(), { today, maxBytes: 100 });
    expect(m.errorRows.some((e) => e.message === "too large")).toBe(true);
  });
  it("keeps hostile titles as plain strings", () => {
    expect(t("T-010").title).toContain("<img src=x");
  });
  it("tolerates garbage", async () => {
    expect(buildBoardModel([], { today })).toEqual({ projects: [], warnings: [], errorRows: [] });
    const m = await boardSource.load(fixtureIO(), undefined);
    expect(m.projects.length).toBe(2);
  });
});
