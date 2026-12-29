import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { parseEventLog } from "./event-log";
import { weeklyClientSummary } from "./weekly-summary";
import type { ClientKeys } from "./types";

const fixture = readFileSync(join(__dirname, "../../../fixtures/events/sample-day.jsonl"), "utf8");
const window = { from: new Date("2026-11-03T00:00:00.000Z"), to: new Date("2026-11-04T00:00:00.000Z") };
const acme: ClientKeys = { slug: "acme", fleet: "acme", brain: "acme-brain", repo: "example/acme-pod", board: "PM/Acme Board" };
const globex: ClientKeys = {
  slug: "globex",
  fleet: "globex",
  brain: "globex-brain",
  repo: "example/globex-pod",
  board: "PM/Globex Board",
};
const read = parseEventLog(fixture);

const GAPS = [
  { from: "2026-11-03T07:15:00.000Z", to: "2026-11-03T07:45:00.000Z", reason: "bridge-error" },
  { from: "2026-11-03T13:00:00.000Z", to: "2026-11-03T20:00:00.000Z", reason: "collector-off" },
] as const;

describe("weeklyClientSummary against the fixture (design doc 10.1)", () => {
  it("acme: every block matches the expected numbers", () => {
    const s = weeklyClientSummary(read, acme, window);
    expect(s.client).toBe("acme");
    expect(s.window).toEqual({ from: "2026-11-03T00:00:00.000Z", to: "2026-11-04T00:00:00.000Z" });
    expect(s.coverage).toEqual({ observedMs: 59_400_000, totalMs: 86_400_000, gaps: GAPS });
    expect(s.fleetService).toEqual({ upMs: 59_400_000, downMs: 0, unknownMs: 27_000_000, wentDown: 0 });
    expect(s.brain).toEqual({
      name: "acme-brain",
      reachableMs: 45_000_000,
      unreachableMs: 14_400_000,
      unknownMs: 27_000_000,
      lost: 1,
    });
    expect(s.agents).toEqual({
      blocked: [
        {
          agent: "junior-dev-1",
          episodes: [{ from: "2026-11-03T02:10:00.000Z", to: "2026-11-03T03:40:00.000Z", observedMs: 5_400_000 }],
        },
        {
          agent: "orchestrator",
          episodes: [{ from: "2026-11-03T11:00:00.000Z", to: "2026-11-03T23:00:00.000Z", observedMs: 18_000_000 }],
        },
      ],
      blockedEpisodes: 2,
      blockedMs: 23_400_000,
      blockedNow: [],
    });
    expect(s.tickets).toEqual({
      moved: 2,
      transitions: 4,
      toDone: 1,
      byTo: { review: 2, done: 1, "in-progress": 1 },
      items: [
        { board: "PM/Acme Board", ticket: "ACME-12", from: "in-progress", to: "review", ts: "2026-11-03T09:05:00.000Z", src: "git" },
        { board: "PM/Acme Board", ticket: "ACME-12", from: "review", to: "done", ts: "2026-11-03T10:30:00.000Z", src: "git" },
        { board: "PM/Acme Board", ticket: "ACME-14", from: "todo", to: "in-progress", ts: "2026-11-03T10:30:00.000Z", src: "git" },
        { board: "PM/Acme Board", ticket: "ACME-14", from: "in-progress", to: "review", ts: "2026-11-03T15:00:00.000Z", src: "git" },
      ],
    });
    expect(s.releases).toEqual({
      inWindow: [{ repo: "example/acme-pod", tag: "v1.4.0", ts: "2026-11-03T12:20:00.000Z", prerelease: false }],
      last: { repo: "example/acme-pod", tag: "v1.4.0", ts: "2026-11-03T12:20:00.000Z" },
    });
    expect(s.deploys).toEqual({ staging: { success: 1, failure: 0 }, production: { success: 0, failure: 0 } });
  });

  it("globex: fleet down for two hours, a change across the gap, and nothing else", () => {
    const s = weeklyClientSummary(read, globex, window);
    expect(s.coverage).toEqual({ observedMs: 59_400_000, totalMs: 86_400_000, gaps: GAPS });
    expect(s.fleetService).toEqual({ upMs: 52_200_000, downMs: 7_200_000, unknownMs: 27_000_000, wentDown: 1 });
    expect(s.brain).toEqual({
      name: "globex-brain",
      reachableMs: 59_400_000,
      unreachableMs: 0,
      unknownMs: 27_000_000,
      lost: 0,
    });
    expect(s.agents).toEqual({ blocked: [], blockedEpisodes: 0, blockedMs: 0, blockedNow: [] });
    expect(s.tickets).toEqual({ moved: 0, transitions: 0, toDone: 0, byTo: {}, items: [] });
    expect(s.releases).toEqual({ inWindow: [], last: null });
    expect(s.deploys).toEqual({ staging: { success: 0, failure: 0 }, production: { success: 0, failure: 0 } });
  });

  it("does not make tickets or releases from another client's board or repo", () => {
    const s = weeklyClientSummary(read, { ...globex, board: "PM/Acme Board" }, window);
    expect(s.tickets.transitions).toBe(4);
    expect(s.releases.last).toBeNull();
  });
});

describe("coverage and gaps", () => {
  const ev = (id: string, ts: string, rest: Record<string, unknown>) =>
    JSON.stringify({ v: 1, id, ts, src: "mac", fleet: null, ...rest }) + "\n";
  const day = { from: new Date("2026-11-03T00:00:00.000Z"), to: new Date("2026-11-04T00:00:00.000Z") };

  it("an empty log is one collector-off gap and no state", () => {
    const s = weeklyClientSummary(parseEventLog(""), acme, day);
    expect(s.coverage).toEqual({
      observedMs: 0,
      totalMs: 86_400_000,
      gaps: [{ from: "2026-11-03T00:00:00.000Z", to: "2026-11-04T00:00:00.000Z", reason: "collector-off" }],
    });
    expect(s.fleetService).toEqual({ upMs: 0, downMs: 0, unknownMs: 86_400_000, wentDown: 0 });
    expect(s.brain).toBeNull();
  });

  it("a capped collector leaves a capped gap until the next Monday, which wins over a bridge error", () => {
    const text =
      ev("m1-0", "2026-11-03T00:00:00.000Z", { kind: "collector.start", collector: "m1", app: "0.2.0", every: 21600 }) +
      ev("m1-1", "2026-11-03T06:00:00.000Z", { kind: "collector.capped", collector: "m1" }) +
      ev("b-0", "2026-11-03T07:00:00.000Z", { kind: "bridge.read", ok: false, error: "ssh-unreachable" });
    const s = weeklyClientSummary(parseEventLog(text), acme, day);
    expect(s.coverage.observedMs).toBe(6 * 3_600_000);
    expect(s.coverage.gaps).toEqual([
      { from: "2026-11-03T06:00:00.000Z", to: "2026-11-04T00:00:00.000Z", reason: "capped" },
    ]);
  });

  it("a run covers twice its period past its last line (here, the last heartbeat)", () => {
    const text =
      ev("m1-0", "2026-11-03T00:00:00.000Z", { kind: "collector.start", collector: "m1", app: "0.2.0", every: 300 }) +
      ev("m1-1", "2026-11-03T00:05:00.000Z", { kind: "collector.heartbeat", collector: "m1" });
    // start covers to the heartbeat at 00:05; the heartbeat covers 2 x 300 s more, to 00:15
    const s = weeklyClientSummary(parseEventLog(text), acme, day);
    expect(s.coverage.observedMs).toBe(15 * 60_000);
  });

  it("an open bridge error runs to the window end and is a bridge-error gap", () => {
    const text =
      ev("m1-0", "2026-11-03T00:00:00.000Z", { kind: "collector.start", collector: "m1", app: "0.2.0", every: 21600 }) +
      ev("b-0", "2026-11-03T22:00:00.000Z", { kind: "bridge.read", ok: false, error: "ssh-auth" });
    // start covers 00:00 to 12:00 (2 x 6 h); nothing covers after that
    const s = weeklyClientSummary(parseEventLog(text), acme, day);
    expect(s.coverage.observedMs).toBe(12 * 3_600_000);
    expect(s.coverage.gaps).toEqual([
      { from: "2026-11-03T12:00:00.000Z", to: "2026-11-03T22:00:00.000Z", reason: "collector-off" },
      { from: "2026-11-03T22:00:00.000Z", to: "2026-11-04T00:00:00.000Z", reason: "bridge-error" },
    ]);
  });
});

describe("coverage across files (LCC-05 0aff959, section 4.3)", () => {
  const ev = (id: string, ts: string, rest: Record<string, unknown>) =>
    JSON.stringify({ v: 1, id, ts, src: "mac", fleet: null, ...rest }) + "\n";
  const day = { from: new Date("2026-11-03T00:00:00.000Z"), to: new Date("2026-11-04T00:00:00.000Z") };

  it("a file that opens mid-run starts with a base collector.start, which covers from its own time", () => {
    // Only this file is loaded: the run's real start (00:00) is not in it.
    const text =
      ev("m1-9", "2026-11-03T12:00:00.000Z", { kind: "collector.start", collector: "m1", app: "0.2.0", every: 21600, base: true }) +
      ev("m1-10", "2026-11-03T18:00:00.000Z", { kind: "collector.heartbeat", collector: "m1" });
    const s = weeklyClientSummary(parseEventLog(text), acme, day);
    expect(s.coverage.observedMs).toBe(12 * 3_600_000);
    expect(s.coverage.gaps).toEqual([
      { from: "2026-11-03T00:00:00.000Z", to: "2026-11-03T12:00:00.000Z", reason: "collector-off" },
    ]);
  });

  it("two files for one run cover the day with no gap, the second file starting with a base start", () => {
    const first = ev("m1-0", "2026-11-03T00:00:00.000Z", { kind: "collector.start", collector: "m1", app: "0.2.0", every: 21600 });
    const second =
      ev("m1-9", "2026-11-03T12:00:00.000Z", { kind: "collector.start", collector: "m1", app: "0.2.0", every: 21600, base: true }) +
      ev("m1-10", "2026-11-03T18:00:00.000Z", { kind: "collector.heartbeat", collector: "m1" });
    const s = weeklyClientSummary(parseEventLog(first, second), acme, day);
    expect(s.coverage).toEqual({ observedMs: 86_400_000, totalMs: 86_400_000, gaps: [] });
  });

  it("heartbeats with no start at all cover nothing, so the whole window is collector-off", () => {
    const text = ev("m9-1", "2026-11-03T10:00:00.000Z", { kind: "collector.heartbeat", collector: "m9" });
    const s = weeklyClientSummary(parseEventLog(text), acme, day);
    expect(s.coverage).toEqual({
      observedMs: 0,
      totalMs: 86_400_000,
      gaps: [{ from: "2026-11-03T00:00:00.000Z", to: "2026-11-04T00:00:00.000Z", reason: "collector-off" }],
    });
  });
});

describe("states and episodes", () => {
  const ev = (id: string, ts: string, rest: Record<string, unknown>) =>
    JSON.stringify({ v: 1, id, ts, src: "mac", fleet: "acme", ...rest }) + "\n";
  const start = ev("m1-0", "2026-11-03T00:00:00.000Z", { kind: "collector.start", fleet: null, collector: "m1", app: "0.2.0", every: 21600 });

  it("a state from before the window holds at its start, and an episode already open starts at window.from", () => {
    const text =
      start +
      ev("a-0", "2026-10-30T10:00:00.000Z", { kind: "agent.state", agent: "x", from: null, to: "blocked" });
    const s = weeklyClientSummary(parseEventLog(text), acme, window);
    // observed time in the window: the start line covers 00:00 to 12:00 (2 x 6 h)
    expect(s.agents.blocked).toEqual([
      { agent: "x", episodes: [{ from: "2026-11-03T00:00:00.000Z", to: null, observedMs: 43_200_000 }] },
    ]);
    expect(s.agents.blockedNow).toEqual(["x"]);
  });

  it("an episode that ended before the window is not counted", () => {
    const text =
      start +
      ev("a-0", "2026-10-30T10:00:00.000Z", { kind: "agent.state", agent: "x", from: null, to: "blocked" }) +
      ev("a-1", "2026-10-30T11:00:00.000Z", { kind: "agent.state", agent: "x", from: "blocked", to: "idle" });
    const s = weeklyClientSummary(parseEventLog(text), acme, window);
    expect(s.agents).toEqual({ blocked: [], blockedEpisodes: 0, blockedMs: 0, blockedNow: [] });
  });

  it("a repeated blocked is not a new episode, and removal (to: null) ends one", () => {
    const text =
      start +
      ev("a-0", "2026-11-03T01:00:00.000Z", { kind: "agent.state", agent: "x", from: null, to: "blocked" }) +
      ev("a-1", "2026-11-03T02:00:00.000Z", { kind: "agent.state", agent: "x", from: "blocked", to: "blocked" }) +
      ev("a-2", "2026-11-03T03:00:00.000Z", { kind: "agent.state", agent: "x", from: "blocked", to: null });
    const s = weeklyClientSummary(parseEventLog(text), acme, window);
    expect(s.agents.blocked[0].episodes).toEqual([
      { from: "2026-11-03T01:00:00.000Z", to: "2026-11-03T03:00:00.000Z", observedMs: 7_200_000 },
    ]);
    expect(s.agents.blockedNow).toEqual([]);
  });

  it("events on the window end belong to the next window", () => {
    const text = start + ev("a-0", "2026-11-04T00:00:00.000Z", { kind: "agent.state", agent: "x", from: null, to: "blocked" });
    const s = weeklyClientSummary(parseEventLog(text), acme, window);
    expect(s.agents.blocked).toEqual([]);
  });

  it("a fleet whose events name another brain gives brain null, never someone else's status", () => {
    const text =
      start +
      ev("r-0", "2026-11-03T00:00:00.000Z", { kind: "brain.reachable", brain: "other-brain", reachable: false });
    expect(weeklyClientSummary(parseEventLog(text), acme, window).brain).toBeNull();
  });

  it("the brain is joined on the name the registry gives, even with another brain in the same fleet", () => {
    const text =
      start +
      ev("r-0", "2026-11-03T00:00:00.000Z", { kind: "brain.reachable", brain: "other-brain", reachable: false }) +
      ev("r-1", "2026-11-03T00:00:00.000Z", { kind: "brain.reachable", brain: "acme-brain", reachable: true });
    const brain = weeklyClientSummary(parseEventLog(text), acme, window).brain;
    expect(brain).toMatchObject({ name: "acme-brain", reachableMs: 12 * 3_600_000, unreachableMs: 0 });
  });

  it("the summary never uses an invalid window", () => {
    expect(() => weeklyClientSummary(read, acme, { from: window.to, to: window.from })).toThrow(RangeError);
  });
});
