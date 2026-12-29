import { describe, it, expect } from "vitest";
import fixture from "../../fixtures/events/sample-day.jsonl?raw";
import design from "../../docs/design/event-history.md?raw";

// LCC-05: the event-log fixture LCC-06 builds its reader against. These checks keep the file, the copy in the design doc
// and the doc's "never recorded" list in step; they are not the reader (that is LCC-06).

const lines = fixture.split("\n");
const parsed = lines.slice(0, -1).map((l) => {
  try {
    return JSON.parse(l) as Record<string, unknown>;
  } catch {
    return null;
  }
});

describe("event log fixture (docs/design/event-history.md)", () => {
  it("is newline-terminated JSONL with no blank lines", () => {
    expect(lines[lines.length - 1]).toBe("");
    expect(lines.slice(0, -1).every((l) => l.length > 0 && l.length <= 1024)).toBe(true);
  });

  it("is copied into the design doc byte for byte", () => {
    const m = design.match(/<!-- fixture:sample-day\.jsonl -->\n```jsonl\n([\s\S]*?)```\n<!-- \/fixture -->/);
    expect(m).not.toBeNull();
    expect(m![1]).toBe(fixture);
  });

  it("holds exactly the robustness lines the doc's expected quality counts", () => {
    const v1 = parsed.filter((e) => e !== null && e.v === 1);
    const ids = v1.map((e) => e!.id);
    expect(parsed.filter((e) => e === null)).toHaveLength(1); // malformed
    expect(parsed.filter((e) => e !== null && e.v !== 1)).toHaveLength(1); // newerVersion
    expect(ids.length - new Set(ids).size).toBe(1); // duplicate
    expect(v1.filter((e) => e!.kind === "cost.sample")).toHaveLength(1); // unknownKind
    expect(lines.length - 1).toBe(37);
  });

  it("every v1 line carries the envelope", () => {
    for (const e of parsed) {
      if (e === null || e.v !== 1) continue;
      expect(typeof e.id).toBe("string");
      expect(e.ts).toMatch(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/);
      expect(new Date(e.ts as string).toISOString()).toBe(e.ts);
      expect(e.kind).toMatch(/^[a-z]+(\.[a-z]+)+$/);
      expect(["mac", "vps", "git", "board", "github"]).toContain(e.src);
      expect("fleet" in e).toBe(true);
      if (e.fleet === null) expect(String(e.kind)).toMatch(/^(collector|bridge)\./);
    }
  });

  it("records nothing from the never-recorded list", () => {
    const never = ["title", "cwd", "foreground_cwd", "pane_id", "url", "token", "text", "body", "output", "message", "fee"];
    for (const e of parsed) {
      if (e === null) continue;
      for (const k of never) expect(Object.keys(e)).not.toContain(k);
    }
  });
});
