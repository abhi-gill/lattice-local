// Pure helpers for the Brain panel. No IPC, no DOM; everything here is safe to unit test directly.
import type { BrainSummary, CapabilityProfile, Health } from "../../ipc/brain-types";

const LABELS: Record<Health, string> = {
  disconnected: "Disconnected",
  connecting: "Connecting",
  connected: "Connected",
  authRequired: "Sign-in required",
  offline: "Offline",
  error: "Error",
};

export function healthLabel(h: Health): string {
  return LABELS[h] ?? "Unknown";
}

/** One-line explanation for states that need user attention; null when nothing to explain. */
export function healthExplanation(h: Health): string | null {
  switch (h) {
    case "authRequired":
      return "This brain needs credentials or sign-in before it can be used.";
    case "offline":
      return "This brain cannot be reached right now.";
    case "error":
      return "The last connection attempt failed.";
    default:
      return null;
  }
}

export interface SlotAvailability {
  search: boolean;
  recall: boolean;
  pages: boolean;
  skills: boolean;
  remember: boolean;
}

/** A tab is available when its slot resolves to a source other than "none". */
export function slotAvailability(profile: CapabilityProfile | null | undefined): SlotAvailability {
  const on = (slot: string) => !!profile?.slots.some((s) => s.slot === slot && s.source !== "none");
  return {
    search: on("search"),
    recall: on("recall"),
    pages: on("getPage") || on("listPages"),
    skills: on("skills"),
    remember: on("remember"),
  };
}

/** Enabled brains first, then by name (case-insensitive). Does not mutate the input. */
export function sortBrains(list: readonly BrainSummary[]): BrainSummary[] {
  return [...list].sort((a, b) => Number(b.enabled) - Number(a.enabled) || a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
}

/** Origin only: never the path, query, fragment or userinfo (which could carry a secret). */
export function displayEndpoint(url: string): string {
  try {
    const u = new URL(url);
    return u.protocol === "http:" || u.protocol === "https:" ? u.origin : u.protocol;
  } catch {
    return "";
  }
}

export function initials(name: string): string {
  const words = name.trim().split(/\s+/).filter(Boolean);
  if (words.length === 0) return "?";
  const chars = words.length === 1 ? [...words[0]].slice(0, 2) : words.slice(0, 2).map((w) => [...w][0]);
  return chars.join("").toUpperCase();
}

/** Fixed user-facing text for a sign-in phase word; nothing from the event payload is echoed. */
export function authPhaseText(phase: string | undefined): string {
  switch (phase) {
    case "started":
      return "Starting sign-in";
    case "waiting":
      return "Waiting for browser";
    case "success":
      return "Signed in";
    case "failed":
      return "Sign-in failed";
    case "cancelled":
      return "Cancelled";
    default:
      return "";
  }
}
