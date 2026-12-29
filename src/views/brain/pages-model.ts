// Pure helpers for the Pages / Skills tabs and the slot-mapping editor. No IPC, no DOM.
// Everything a brain returns is untrusted; these helpers only shape it for text-node rendering (D-15).
import { parseBrainError, type BrainSkill, type CapabilityProfile, type PageRef, type PagesPage, type Slot, type SlotSource } from "../../ipc/brain-types";

/** Append a page of refs to the list, de-duplicating by id and keeping first-seen order. */
export function appendPage(existing: PageRef[], page: PagesPage): PageRef[] {
  const seen = new Set(existing.map((p) => p.id));
  const out = [...existing];
  for (const p of page.items) {
    if (seen.has(p.id)) continue;
    seen.add(p.id);
    out.push(p);
  }
  return out;
}

// C0/C1 controls (except tab and newline), DEL, and bidi/zero-width formatting characters.
const HIDDEN = new RegExp("[\\u0000-\\u0008\\u000B-\\u001F\\u007F-\\u009F\\u061C\\u200B-\\u200F\\u202A-\\u202E\\u2060-\\u2069\\uFEFF]", "g");

/** Defense in depth on top of Rust-side sanitising: strips control and bidi characters again. */
export function sanitizeForDisplay(s: string | null | undefined): string {
  return (s ?? "").replace(HIDDEN, "");
}

/** At most `n` code points, with an ellipsis when cut. */
export function shortBody(body: string, n: number): string {
  const chars = [...sanitizeForDisplay(body)];
  return chars.length <= n ? chars.join("") : `${chars.slice(0, Math.max(0, n)).join("")}…`;
}

/** One-line summary: name plus the first line of the description (shortened). */
export function skillSummary(skill: Pick<BrainSkill, "name" | "description">): { name: string; blurb: string } {
  const firstLine = sanitizeForDisplay(skill.description).split("\n")[0]?.trim() ?? "";
  return { name: sanitizeForDisplay(skill.name) || "(unnamed skill)", blurb: shortBody(firstLine, 160) };
}

/** Fixed, brain-independent sentences. Never echoes the raw error text from the brain. */
export function readErrorMessage(e: unknown, what: "pages" | "skills" | "page" | "skill"): string {
  const code = parseBrainError(e).code;
  switch (code) {
    case "offline":
      return "This brain is offline and has nothing cached for this request.";
    case "auth_required":
      return `This brain needs sign-in before ${what} can be read.`;
    case "invalid":
      return "This brain rejected the request.";
    default:
      return `Could not load ${what}.`;
  }
}

/** Fixed sentences for slot-mapping failures. */
export function slotErrorMessage(e: unknown): string {
  const code = parseBrainError(e).code;
  switch (code) {
    case "offline":
      return "This brain is offline.";
    case "auth_required":
      return "This brain needs sign-in.";
    case "invalid":
      return "This brain does not offer that tool for this slot.";
    default:
      return "Could not update the slot mapping.";
  }
}

export const SLOT_ORDER: readonly Slot[] = ["search", "recall", "remember", "getPage", "listPages", "skills"];

export const SLOT_LABEL: Record<Slot, string> = {
  search: "Search",
  recall: "Recall",
  remember: "Remember",
  getPage: "Get page",
  listPages: "List pages",
  skills: "Skills",
};

const SOURCE_LABEL: Record<SlotSource, string> = {
  preset: "Preset",
  override: "You chose",
  suggested: "Suggested",
  resourceFallback: "Resources",
  promptFallback: "Prompts",
  none: "Not exposed",
};

export function sourceLabel(s: SlotSource): string {
  return SOURCE_LABEL[s] ?? "Not exposed";
}

/** True when the brain can list pages (the Pages tab needs a list, not only single-page fetch). */
export function canListPages(profile: CapabilityProfile | null | undefined): boolean {
  return !!profile?.slots.some((s) => s.slot === "listPages" && s.source !== "none");
}

/** Input schema as indented text, bounded. */
export function formatSchema(schema: unknown, max = 4000): string {
  let text: string;
  try {
    text = JSON.stringify(schema ?? null, null, 2) ?? "null";
  } catch {
    text = "(schema could not be shown)";
  }
  return shortBody(text, max);
}
