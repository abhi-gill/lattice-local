// @vitest-environment node
import { describe, it, expect } from "vitest";
import { loadAgentFixture } from "./fixture-vault";
import { memoryIO } from "../io";

describe("loadAgentFixture", () => {
  it("keys files by vault-relative POSIX path and includes dotfiles", () => {
    const f = loadAgentFixture();
    expect(f["PM/Alpha Board/_project.md"]).toContain("pm-project: true");
    expect(f["_System/jobs.json"]).toBeTruthy();
    expect(f[".okflintrc.json"]).toBeTruthy();
    expect(Object.keys(f).every((k) => !k.includes("\\"))).toBe(true);
  });

  it("swaps manifests and jobs variants", () => {
    expect(JSON.parse(loadAgentFixture({ manifests: "empty" })["_System/Runs/manifests.json"])).toEqual({ runs: [] });
    expect(() => JSON.parse(loadAgentFixture({ manifests: "malformed" })["_System/Runs/manifests.json"])).toThrow();
    const jobs = JSON.parse(loadAgentFixture({ jobs: "all-null" })["_System/jobs.json"]);
    expect(jobs.jobs["slack-sweep"].last_run).toBeNull();
  });

  it("memoryIO reads null for missing and lists sorted", async () => {
    const io = memoryIO({ "b.md": "B", "a.md": "A" });
    expect(await io.read("missing")).toBeNull();
    expect(await io.read("a.md")).toBe("A");
    expect(io.list()).toEqual(["a.md", "b.md"]);
  });
});
