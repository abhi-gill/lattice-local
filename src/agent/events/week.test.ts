import { describe, it, expect } from "vitest";
import { isoWeek, ownerWeek, weeksOverlapping } from "./week";

// The owner's week (Decision on issue #6): Monday 00:00 America/Chicago. 2026's US DST ends on Sunday 2026-11-01.

describe("ownerWeek", () => {
  it("is Monday 00:00 Chicago (CST, UTC-6) to the next Monday", () => {
    const w = ownerWeek(new Date("2026-11-04T15:00:00.000Z"));
    expect(w.from.toISOString()).toBe("2026-11-02T06:00:00.000Z");
    expect(w.to.toISOString()).toBe("2026-11-09T06:00:00.000Z");
  });

  it("spans the DST change: 169 hours from a CDT Monday to a CST Monday (the clock falls back an hour)", () => {
    const w = ownerWeek(new Date("2026-10-28T12:00:00.000Z"));
    expect(w.from.toISOString()).toBe("2026-10-26T05:00:00.000Z");
    expect(w.to.toISOString()).toBe("2026-11-02T06:00:00.000Z");
    expect((w.to.getTime() - w.from.getTime()) / 3_600_000).toBe(169);
  });

  it("a Sunday night in Chicago belongs to the week that started six days before, a Monday 00:00 to its own week", () => {
    expect(ownerWeek(new Date("2026-11-09T05:59:59.000Z")).from.toISOString()).toBe("2026-11-02T06:00:00.000Z");
    expect(ownerWeek(new Date("2026-11-09T06:00:00.000Z")).from.toISOString()).toBe("2026-11-09T06:00:00.000Z");
  });
});

describe("isoWeek and weeksOverlapping (the same rule as the Rust writer)", () => {
  it("names weeks at the year edges like crates/event-log", () => {
    expect(isoWeek(Date.parse("2026-11-03T00:00:00Z"))).toBe("2026-W45");
    expect(isoWeek(Date.parse("2026-11-01T23:59:59Z"))).toBe("2026-W44");
    expect(isoWeek(Date.parse("2021-01-03T12:00:00Z"))).toBe("2020-W53");
    expect(isoWeek(Date.parse("2024-12-30T00:00:00Z"))).toBe("2025-W01");
  });

  it("a Chicago week reads two UTC files", () => {
    expect(weeksOverlapping(ownerWeek(new Date("2026-11-04T15:00:00Z")))).toEqual(["2026-W45", "2026-W46"]);
  });
});
