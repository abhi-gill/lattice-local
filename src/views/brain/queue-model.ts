// Pure helpers for the offline write queue view. Fixed sentences only: server text is never echoed (D-15).
import type { QueueItem, QueueState } from "../../ipc/brain-types";

const LABELS: Record<QueueState, string> = {
  pending: "Waiting to send",
  sending: "Sending",
  sent: "Saved",
  failed: "Failed",
  uncertain: "Unconfirmed",
  held: "Held for review",
  blocked_auth: "Sign-in required",
};

export function stateLabel(state: QueueState): string {
  return LABELS[state] ?? "Unknown";
}

/** Explanation shown under an item; null when the state needs none. */
export function stateHelp(item: Pick<QueueItem, "state">): string | null {
  switch (item.state) {
    case "uncertain":
      return "May already be saved. Retry sends it again; Discard drops it.";
    case "held":
      return "The brain's server address changed. Review before delivering.";
    case "blocked_auth":
      return "Re-enter this brain's credential to resume.";
    case "failed":
      return "This note could not be saved. Retry sends it again; Discard drops it.";
    case "pending":
      return "Will be sent when the brain is reachable.";
    default:
      return null;
  }
}

export function canRetry(item: Pick<QueueItem, "state">): boolean {
  return item.state === "failed" || item.state === "uncertain" || item.state === "held";
}

/** Never while a send is in flight, and nothing to discard once saved. */
export function canDiscard(item: Pick<QueueItem, "state">): boolean {
  return item.state !== "sending" && item.state !== "sent";
}

/** Items that still need the brain or the user: everything except saved. */
export function pendingCount(items: readonly Pick<QueueItem, "state">[]): number {
  return items.filter((i) => i.state !== "sent").length;
}

/** Oldest first, as delivered. */
export function sortQueue(items: readonly QueueItem[]): QueueItem[] {
  return [...items].sort((a, b) => a.createdAt - b.createdAt || a.id - b.id);
}
