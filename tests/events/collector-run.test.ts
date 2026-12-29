import { describe, it, expect } from "vitest";
import golden from "../../fixtures/events/collector-run.jsonl?raw";
import { parseEventLog } from "../../src/agent/events/event-log";
import { weeklyClientSummary, weeklyCoverage } from "../../src/agent/events/weekly-summary";

// LCC-19: the Rust collector's own output (src-tauri/crates/event-log, `golden_run`), read by LCC-06's reader. The writer
// and the reader are separate code; this keeps them agreeing on every line the collector writes.

const day = { from: new Date("2026-11-03T00:00:00.000Z"), to: new Date("2026-11-04T00:00:00.000Z") };
const H = 3_600_000;

describe("the collector's golden run (fixtures/events/collector-run.jsonl)", () => {
  const read = parseEventLog(golden);

  it("is accepted line for line by the reader", () => {
    expect(read.quality).toEqual({ lines: 20, accepted: 20, malformed: 0, duplicate: 0, unknownKind: 0, newerVersion: 0 });
    expect(read.oversizeFiles).toBe(0);
  });

  it("gives the coverage the run implies", () => {
    const c = weeklyCoverage(read, day);
    expect(c.observedMs).toBe(12.5 * H);
    expect(c.gaps).toEqual([
      { from: "2026-11-03T07:15:00.000Z", to: "2026-11-03T07:45:00.000Z", reason: "bridge-error" },
      { from: "2026-11-03T13:00:00.000Z", to: "2026-11-04T00:00:00.000Z", reason: "collector-off" },
    ]);
  });

  it("gives the same coverage as the client summary, and the state times", () => {
    const acme = { slug: "acme", fleet: "acme", brain: "acme-brain", repo: "example/acme-pod", board: "PM/Acme Board" };
    const s = weeklyClientSummary(read, acme, day);
    expect(s.coverage).toEqual(weeklyCoverage(read, day));
    expect(s.fleetService).toEqual({ upMs: 7.25 * H, downMs: 5.25 * H, unknownMs: 11.5 * H, wentDown: 1 });
    expect(s.brain).toEqual({ name: "acme-brain", reachableMs: 7.25 * H, unreachableMs: 5.25 * H, unknownMs: 11.5 * H, lost: 1 });
    expect(s.agents.blocked).toEqual([
      { agent: "junior-dev-1", episodes: [{ from: "2026-11-03T02:10:00.000Z", to: "2026-11-03T03:40:00.000Z", observedMs: 1.5 * H }] },
    ]);
    expect(s.agents.blockedNow).toEqual([]);
  });
});
