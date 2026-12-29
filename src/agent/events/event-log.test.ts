import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { FILE_CAP, LINE_CAP, parseEventLog } from "./event-log";

const fixture = readFileSync(join(__dirname, "../../../fixtures/events/sample-day.jsonl"), "utf8");

const env = (over: Record<string, unknown>) => ({
  v: 1,
  id: "m1-0",
  ts: "2026-11-03T02:00:00.000Z",
  src: "mac",
  fleet: "acme",
  ...over,
});
const agentLine = (over: Record<string, unknown> = {}) =>
  JSON.stringify(env({ kind: "agent.state", agent: "junior-dev-1", from: "working", to: "blocked", ...over })) + "\n";

describe("fixture (LCC-05 sample-day.jsonl)", () => {
  it("reads the quality counts from design doc 10.1", () => {
    const read = parseEventLog(fixture);
    expect(read.quality).toEqual({ lines: 37, accepted: 33, malformed: 1, duplicate: 1, unknownKind: 1, newerVersion: 1 });
    expect(read.oversizeFiles).toBe(0);
    expect(read.events).toHaveLength(33);
  });

  it("holds no never-recorded key (design doc section 6)", () => {
    for (const line of fixture.split("\n").filter(Boolean)) {
      let obj: Record<string, unknown>;
      try {
        obj = JSON.parse(line) as Record<string, unknown>;
      } catch {
        continue; // the one deliberately truncated line (malformed on purpose, section 10)
      }
      for (const key of ["title", "cwd", "foreground_cwd", "pane_id", "url", "token", "message", "notes", "fee"]) {
        expect(key in obj, `${key} in ${line}`).toBe(false);
      }
    }
  });

  it("sorts by ts, keeping file order for equal ts (the baselines at 00:00 stay in written order)", () => {
    const events = parseEventLog(fixture).events;
    const at0 = events.filter((e) => e.ts === "2026-11-03T00:00:00.000Z").map((e) => e.id);
    expect(at0).toEqual([
      "m1793664000000-0",
      "m1793664000000-1",
      "m1793664000000-2",
      "m1793664000000-3",
      "m1793664000000-4",
      "m1793664000000-5",
      "m1793664000000-6",
      "m1793664000000-7",
    ]);
    const ts = events.map((e) => Date.parse(e.ts));
    expect([...ts].sort((a, b) => a - b)).toEqual(ts);
  });

  it("keeps the first copy of the duplicated ticket line", () => {
    const events = parseEventLog(fixture).events.filter((e) => e.id === "git:0000000000000000000000000000000000000c03:PM/Acme Board:ACME-14");
    expect(events).toHaveLength(1);
    expect(events[0].ts).toBe("2026-11-03T15:00:00.000Z");
  });
});

describe("tolerant reading", () => {
  it("reads an empty file as no lines", () => {
    expect(parseEventLog("")).toEqual({
      events: [],
      quality: { lines: 0, accepted: 0, malformed: 0, duplicate: 0, unknownKind: 0, newerVersion: 0 },
      oversizeFiles: 0,
    });
  });

  it("drops a final line with no newline without counting it", () => {
    const text = agentLine() + '{"v":1,"id":"torn';
    expect(parseEventLog(text).quality).toMatchObject({ lines: 1, accepted: 1, malformed: 0 });
  });

  it("counts bad JSON as malformed and keeps going", () => {
    const read = parseEventLog("not json\n" + agentLine({ id: "m1-1" }));
    expect(read.quality).toMatchObject({ lines: 2, accepted: 1, malformed: 1 });
  });

  it("counts a line over the byte cap as malformed, even when every field is valid", () => {
    const padded = JSON.stringify(env({ kind: "agent.state", agent: "a", from: null, to: "idle", pad: "x".repeat(LINE_CAP) }));
    expect(new TextEncoder().encode(padded).length).toBeGreaterThan(LINE_CAP);
    expect(parseEventLog(padded + "\n").quality).toMatchObject({ accepted: 0, malformed: 1 });
  });

  it("counts a v other than 1 as newerVersion, before any other check", () => {
    const read = parseEventLog('{"v":2,"id":"x"}\n');
    expect(read.quality).toMatchObject({ lines: 1, newerVersion: 1, malformed: 0 });
  });

  it("counts an unknown kind as unknownKind, not malformed", () => {
    const read = parseEventLog(JSON.stringify(env({ kind: "cost.sample", usd: 1 })) + "\n");
    expect(read.quality).toMatchObject({ unknownKind: 1, malformed: 0, accepted: 0 });
  });

  it("counts a repeated id as duplicate and keeps the first", () => {
    const read = parseEventLog(agentLine({ to: "blocked" }) + agentLine({ to: "idle" }));
    expect(read.quality).toMatchObject({ accepted: 1, duplicate: 1 });
    expect(read.events[0]).toMatchObject({ to: "blocked" });
  });

  it("drops a line that carries a never-recorded key", () => {
    const read = parseEventLog(JSON.stringify(env({ kind: "fleet.service", active: true, title: "Ship it" })) + "\n");
    expect(read.quality).toMatchObject({ accepted: 0, malformed: 1 });
  });

  it("rejects a value that breaks a pattern or enum", () => {
    const bad = [
      { kind: "agent.state", agent: "Junior Dev", from: null, to: "idle" },
      { kind: "agent.state", agent: "a", from: null, to: "asleep" },
      { kind: "ticket.status", board: "/PM/Board", ticket: "T-1", from: null, to: "done", src: "git" },
      { kind: "ticket.status", board: "PM/../Board", ticket: "T-1", from: null, to: "done", src: "git" },
      { kind: "ticket.status", board: "PM/Board", ticket: "T-1", from: null, to: "weird", src: "git" },
      { kind: "ticket.status", board: "PM/Board", ticket: "T-1", from: null, to: "done", src: "mac" },
      { kind: "release.published", repo: "no-slash", tag: "v1", prerelease: false, src: "github" },
      { kind: "collector.start", collector: "m1", app: "0.2.0", every: 0, fleet: null, src: "mac" },
      { kind: "collector.heartbeat", collector: "m1", fleet: "acme", src: "mac" },
      { kind: "bridge.read", ok: false, error: "password-prompt", fleet: null, src: "mac" },
    ];
    const text = bad.map((b, i) => JSON.stringify(env({ id: `bad-${i}`, ts: "2026-11-03T02:00:00.000Z", ...b })) + "\n").join("");
    const read = parseEventLog(text);
    expect(read.quality).toMatchObject({ lines: bad.length, accepted: 0, malformed: bad.length });
  });

  it("dedupe runs last: a malformed first line does not hide a valid later line with the same id", () => {
    const read = parseEventLog(agentLine({ id: "same", to: "asleep" }) + agentLine({ id: "same", to: "idle" }));
    expect(read.quality).toMatchObject({ lines: 2, accepted: 1, malformed: 1, duplicate: 0 });
    expect(read.events[0]).toMatchObject({ id: "same", to: "idle" });
  });

  it("a valid line followed by a malformed line with the same id is malformed, not a duplicate", () => {
    const read = parseEventLog(agentLine({ id: "same", to: "idle" }) + agentLine({ id: "same", to: "asleep" }));
    expect(read.quality).toMatchObject({ accepted: 1, malformed: 1, duplicate: 0 });
  });

  it("an unknown-kind line claims no id", () => {
    const unknown = JSON.stringify(env({ id: "same", kind: "cost.sample", usd: 1 })) + "\n";
    const read = parseEventLog(unknown + agentLine({ id: "same", to: "idle" }));
    expect(read.quality).toMatchObject({ unknownKind: 1, accepted: 1, duplicate: 0 });
  });

  it("src must fit the kind: a release from mac and an agent state from github are both malformed", () => {
    const release = JSON.stringify(
      env({ id: "r", kind: "release.published", src: "mac", fleet: null, repo: "o/r", tag: "v1", prerelease: false }),
    );
    const agent = JSON.stringify(env({ id: "s", kind: "agent.state", src: "github", agent: "a", from: null, to: "idle" }));
    expect(parseEventLog(release + "\n" + agent + "\n").quality).toMatchObject({ accepted: 0, malformed: 2 });
  });

  it("extra keys on a known kind are ignored", () => {
    expect(parseEventLog(agentLine({ colour: "red" })).quality).toMatchObject({ accepted: 1, malformed: 0 });
  });

  it("a missing v counts as newerVersion", () => {
    const noV = JSON.stringify({ id: "nv", ts: "2026-11-03T02:00:00.000Z", src: "mac", fleet: "acme", kind: "agent.state", agent: "a", from: null, to: "idle" });
    expect(parseEventLog(noV + "\n").quality).toMatchObject({ newerVersion: 1, malformed: 0, accepted: 0 });
  });

  it("a blank line inside a file is malformed", () => {
    const read = parseEventLog(agentLine() + "\n" + agentLine({ id: "m1-1" }));
    expect(read.quality).toMatchObject({ lines: 3, accepted: 2, malformed: 1 });
  });

  it("skips a text over the file cap whole and counts it", () => {
    const read = parseEventLog("x".repeat(FILE_CAP + 1), agentLine());
    expect(read.oversizeFiles).toBe(1);
    expect(read.quality.lines).toBe(1);
    expect(read.events).toHaveLength(1);
  });

  it("keeps file order across several texts", () => {
    const a = agentLine({ id: "a-0", ts: "2026-11-03T05:00:00.000Z" });
    const b = agentLine({ id: "b-0", ts: "2026-11-03T05:00:00.000Z" });
    expect(parseEventLog(a, b).events.map((e) => e.id)).toEqual(["a-0", "b-0"]);
    expect(parseEventLog(b, a).events.map((e) => e.id)).toEqual(["b-0", "a-0"]);
  });
});
