// Pure model for the Remember dialog. The write target is chosen by the user and nothing else (D-06, BRAIN-07).
import type { BrainSummary, CapabilityProfile } from "../../../ipc/brain-types";
import { parseBrainError } from "../../../ipc/brain-types";

export const MAX_REMEMBER_CHARS = 100000;

export interface Target {
  brain: BrainSummary;
  eligible: boolean;
  /** Fixed sentence; present exactly when not eligible. */
  reason?: string;
}

/** A brain can receive a write only with the Write scope, a credential (or none needed) and a confirmed remember slot. */
export function eligibleTargets(brains: readonly BrainSummary[], profiles: Readonly<Record<string, CapabilityProfile | undefined>>): Target[] {
  return brains.map((brain) => {
    const slot = profiles[brain.id]?.slots.find((s) => s.slot === "remember");
    const mapped = !!slot && (slot.source === "preset" || slot.source === "override") && slot.confirmed && slot.tool !== null;
    let reason: string | undefined;
    if (!brain.enabled) reason = "Disabled";
    else if (!brain.scopes.includes("write")) reason = "Read-only brain";
    else if (brain.auth !== "none" && !brain.hasCredential) reason = "No credential";
    else if (!mapped) reason = "No remember tool mapped";
    return reason ? { brain, eligible: false, reason } : { brain, eligible: true };
  });
}

/**
 * The only eligible brain is preselected. With two or more there is NO preselection: the active brain is deliberately
 * not used, so the user must make an explicit choice (T-ISO-13).
 */
export function initialSelection(targets: readonly Target[]): string | null {
  const ok = targets.filter((t) => t.eligible);
  return ok.length === 1 ? ok[0]!.brain.id : null;
}

export function confirmLabel(selected: Pick<BrainSummary, "name"> | null): string {
  return selected ? `Save to ${selected.name}` : "Choose a brain";
}

export function textProblem(text: string): string | null {
  if (text.trim().length === 0) return "Enter some text to remember.";
  if ([...text].length > MAX_REMEMBER_CHARS) return `Text is longer than ${MAX_REMEMBER_CHARS} characters.`;
  return null;
}

const MESSAGES: Record<string, string> = {
  scope: "This brain's local policy does not allow writing.",
  invalid: "That could not be saved. Check the text and that this brain has a remember tool mapped.",
  unknown: "That brain no longer exists.",
  offline: "The brain could not be reached. Nothing was saved.",
  auth_required: "This brain needs a credential or sign-in before it can save.",
};

/** Fixed user-facing sentences only; server-provided text is never echoed. */
export function rememberError(e: unknown): string {
  return MESSAGES[parseBrainError(e).code] ?? "Something went wrong. Nothing was saved.";
}

const STATE_TEXT: Record<string, string> = {
  pending: "Queued for",
  sending: "Sending to",
  sent: "Saved to",
  failed: "Failed for",
  uncertain: "May already be saved in",
  held: "Held for",
  blocked_auth: "Waiting for sign-in at",
};

export function receiptText(state: string, brainName: string): string {
  return `${STATE_TEXT[state] ?? "Queued for"} ${brainName}`;
}
