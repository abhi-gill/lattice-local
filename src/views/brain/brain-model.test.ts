import { describe, expect, it } from "vitest";
import type { BrainSummary, CapabilityProfile, SlotResolution } from "../../ipc/brain-types";
import { displayEndpoint, healthExplanation, healthLabel, initials, slotAvailability, sortBrains } from "./brain-model";

const brain = (name: string, enabled = true): BrainSummary => ({
  id: name,
  name,
  endpoint: "https://x.example/mcp",
  transport: "http",
  auth: "bearer",
  scopes: ["read"],
  enabled,
  presetId: null,
  allowPrivateNetwork: false,
  hasCredential: false,
  health: "disconnected",
  slotOverrides: {},
});

const profile = (slots: SlotResolution[]): CapabilityProfile => ({ brainId: "b", tools: [], resources: [], prompts: [], slots });

describe("brain-model", () => {
  it("labels every health state", () => {
    expect(healthLabel("connected")).toBe("Connected");
    expect(healthLabel("authRequired")).toBe("Sign-in required");
    expect(healthLabel("offline")).toBe("Offline");
    expect(healthLabel("error")).toBe("Error");
    expect(healthLabel("connecting")).toBe("Connecting");
    expect(healthLabel("disconnected")).toBe("Disconnected");
  });

  it("explains only states needing attention", () => {
    expect(healthExplanation("connected")).toBeNull();
    expect(healthExplanation("authRequired")).toContain("sign-in");
    expect(healthExplanation("offline")).toContain("reached");
  });

  it("slotAvailability treats source none as unavailable", () => {
    const a = slotAvailability(
      profile([
        { slot: "search", tool: "search", source: "preset", confirmed: true },
        { slot: "recall", tool: null, source: "none", confirmed: false },
        { slot: "listPages", tool: "list", source: "suggested", confirmed: false },
        { slot: "remember", tool: "remember", source: "override", confirmed: true },
      ]),
    );
    expect(a).toEqual({ search: true, recall: false, pages: true, skills: false, remember: true });
  });

  it("slotAvailability with no profile is all false", () => {
    expect(Object.values(slotAvailability(null)).every((v) => v === false)).toBe(true);
  });

  it("sortBrains puts enabled first, then by name, without mutating", () => {
    const input = [brain("zeta"), brain("Alpha", false), brain("beta")];
    expect(sortBrains(input).map((b) => b.name)).toEqual(["beta", "zeta", "Alpha"]);
    expect(input.map((b) => b.name)).toEqual(["zeta", "Alpha", "beta"]);
  });

  it("displayEndpoint keeps only the origin", () => {
    expect(displayEndpoint("https://user:pw@brain.example:8443/mcp?token=abc#x")).toBe("https://brain.example:8443");
    expect(displayEndpoint("not a url")).toBe("");
    expect(displayEndpoint("stdio:foo")).toBe("stdio:");
  });

  it("initials", () => {
    expect(initials("Team Brain")).toBe("TB");
    expect(initials("notes")).toBe("NO");
    expect(initials("  ")).toBe("?");
  });
});
