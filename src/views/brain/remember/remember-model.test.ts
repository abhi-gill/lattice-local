import { describe, expect, it } from "vitest";
import type { BrainSummary, CapabilityProfile, SlotResolution } from "../../../ipc/brain-types";
import { confirmLabel, eligibleTargets, initialSelection, receiptText, rememberError, textProblem } from "./remember-model";

const brain = (id: string, over: Partial<BrainSummary> = {}): BrainSummary => ({
  id,
  name: id.toUpperCase(),
  endpoint: "https://x.example/mcp",
  transport: "http",
  auth: "bearer",
  scopes: ["read", "write"],
  enabled: true,
  presetId: "gbrain",
  allowPrivateNetwork: false,
  hasCredential: true,
  health: "connected",
  slotOverrides: {},
  ...over,
});

const profile = (id: string, remember: Partial<SlotResolution> = {}): CapabilityProfile => ({
  brainId: id,
  tools: [],
  resources: [],
  prompts: [],
  slots: [{ slot: "remember", tool: "remember", source: "preset", confirmed: true, ...remember }],
});

describe("remember-model", () => {
  it("two_eligible_means_no_preselection", () => {
    const t = eligibleTargets([brain("a"), brain("b")], { a: profile("a"), b: profile("b") });
    expect(t.every((x) => x.eligible)).toBe(true);
    expect(initialSelection(t)).toBeNull();
  });

  it("one_eligible_is_preselected", () => {
    const t = eligibleTargets([brain("a"), brain("b", { scopes: ["read"] })], { a: profile("a"), b: profile("b") });
    expect(initialSelection(t)).toBe("a");
  });

  it("none_eligible_is_null", () => {
    expect(initialSelection(eligibleTargets([brain("a", { enabled: false })], { a: profile("a") }))).toBeNull();
  });

  it("readonly_brain_ineligible_with_reason", () => {
    const [t] = eligibleTargets([brain("a", { scopes: ["read"] })], { a: profile("a") });
    expect(t).toMatchObject({ eligible: false, reason: "Read-only brain" });
  });

  it("other_reasons_are_fixed_strings", () => {
    const r = (b: BrainSummary, p?: CapabilityProfile) => eligibleTargets([b], { [b.id]: p })[0]!.reason;
    expect(r(brain("a", { enabled: false }), profile("a"))).toBe("Disabled");
    expect(r(brain("a", { hasCredential: false }), profile("a"))).toBe("No credential");
    expect(r(brain("a"), undefined)).toBe("No remember tool mapped");
    expect(r(brain("a"), profile("a", { source: "suggested" }))).toBe("No remember tool mapped");
    expect(r(brain("a"), profile("a", { source: "override", confirmed: false }))).toBe("No remember tool mapped");
    expect(eligibleTargets([brain("a", { auth: "none", hasCredential: false })], { a: profile("a", { source: "override" }) })[0]!.eligible).toBe(true);
  });

  it("label_names_target", () => {
    expect(confirmLabel(brain("a", { name: "Work" }))).toBe("Save to Work");
    expect(confirmLabel(null)).toBe("Choose a brain");
  });

  it("validates text and maps errors to fixed sentences", () => {
    expect(textProblem("  ")).not.toBeNull();
    expect(textProblem("ok")).toBeNull();
    expect(textProblem("x".repeat(100001))).not.toBeNull();
    expect(rememberError("[brain/scope] <b>secret</b>")).not.toContain("secret");
    expect(rememberError("[brain/offline] x")).toContain("could not be reached");
    expect(rememberError("weird")).toContain("Something went wrong");
    expect(receiptText("pending", "Work")).toBe("Queued for Work");
  });
});
