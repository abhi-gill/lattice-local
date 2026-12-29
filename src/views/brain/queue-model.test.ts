import { describe, expect, it } from "vitest";
import type { QueueItem, QueueState } from "../../ipc/brain-types";
import { canDiscard, canRetry, pendingCount, sortQueue, stateHelp, stateLabel } from "./queue-model";

const item = (state: QueueState, id = 1, createdAt = 0): QueueItem => ({ id, brainId: "b", clientRequestId: "c", tool: "t", state, attempts: 0, lastError: null, createdAt, preview: "p" });

describe("queue-model", () => {
  it("uncertain_without_key_help_text", () => {
    expect(stateHelp(item("uncertain"))).toBe("May already be saved. Retry sends it again; Discard drops it.");
  });
  it("help texts for held, blocked_auth, failed", () => {
    expect(stateHelp(item("held"))).toContain("server address changed");
    expect(stateHelp(item("blocked_auth"))).toContain("credential");
    expect(stateHelp(item("failed"))).not.toBeNull();
    expect(stateHelp(item("sent"))).toBeNull();
  });
  it("labels every state", () => {
    for (const s of ["pending", "sending", "sent", "failed", "uncertain", "held", "blocked_auth"] as QueueState[]) expect(stateLabel(s).length).toBeGreaterThan(0);
  });
  it("retry and discard rules", () => {
    expect(canRetry(item("uncertain"))).toBe(true);
    expect(canRetry(item("pending"))).toBe(false);
    expect(canDiscard(item("sending"))).toBe(false);
    expect(canDiscard(item("sent"))).toBe(false);
    expect(canDiscard(item("pending"))).toBe(true);
  });
  it("counts pending and sorts oldest first", () => {
    expect(pendingCount([item("pending"), item("sent"), item("uncertain")])).toBe(2);
    expect(sortQueue([item("pending", 2, 5), item("pending", 1, 9)]).map((i) => i.id)).toEqual([2, 1]);
  });
});
