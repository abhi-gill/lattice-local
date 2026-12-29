import type {
  InboxBoxSummary,
  InboxMessage,
  InboxTickEvent,
  LocalHerdInboxSnapshot,
} from "../../ipc/fleet";

export type InboxDirection = "all" | "sent" | "received";
export type InboxStateFilter = "all" | "new" | "cur" | "done" | "unanswered";

export interface InboxMessageFilter {
  herd: string;
  address: string | null;
  addressInboxId?: string | null;
  direction: InboxDirection;
  kind: string;
  state: InboxStateFilter;
  query: string;
}

export interface InboxThreadSummary {
  inboxId: string;
  threadId: string;
  subject: string;
  messages: InboxMessage[];
  latest: InboxMessage;
  participants: string[];
  count: number;
  hasUnanswered: boolean;
  hasUnread: boolean;
}

function addressHerd(addr: string): string {
  const at = addr.indexOf("@");
  return at === -1 ? "" : addr.slice(at + 1);
}

/** Return sorted list of unique local herd names present in the inbox snapshot. */
export function extractHerds(snap: LocalHerdInboxSnapshot): string[] {
  const set = new Set<string>(snap.localHerds);
  for (const b of snap.boxes) {
    if (b.herd) set.add(b.herd);
  }
  return [...set].sort((a, b) => a.localeCompare(b));
}

/** Resolve a requested fleet slug (including `<herd>-local` disambiguated names) against known herds. */
export function resolveHerdFocus(requested: string, availableHerds: string[]): string {
  const clean = requested.trim();
  if (!clean) return "all";
  if (availableHerds.includes(clean)) return clean;
  if (clean.endsWith("-local")) {
    const stripped = clean.slice(0, -"-local".length);
    if (availableHerds.includes(stripped)) return stripped;
  }
  return "all";
}

/** True when a message belongs to `herd` (`from` or any `to` address ends with `@<herd>`). */
export function messageMatchesHerd(m: InboxMessage, herd: string): boolean {
  if (!herd || herd === "all") return true;
  if (addressHerd(m.from) === herd) return true;
  return m.to.some((t) => addressHerd(t) === herd);
}

/** Filter boxes shown in the Role Activity strip when a herd is selected (keeps `operator`). */
export function filterBoxesByHerd(boxes: InboxBoxSummary[], herd: string): InboxBoxSummary[] {
  if (!herd || herd === "all") return boxes;
  return boxes.filter((b) => b.address === "operator" || b.herd === herd);
}

/** Summarize an inbox message's aggregate delivery state when `address` is not narrowed. */
export function overallMessageState(m: InboxMessage): "new" | "cur" | "done" | "sent" {
  const vals = Object.values(m.recipientStates);
  if (vals.length === 0) return "sent";
  if (vals.includes("new")) return "new";
  if (vals.includes("cur")) return "cur";
  return "done";
}

function matchesState(m: InboxMessage, state: InboxStateFilter, address: string | null): boolean {
  if (state === "all") return true;
  if (state === "unanswered") return m.unanswered;
  if (address && m.recipientStates[address]) {
    return m.recipientStates[address] === state;
  }
  return Object.values(m.recipientStates).includes(state);
}

/** Filter messages (assuming `messages` is already newest-first, preserving order). */
export function filterMessages(messages: InboxMessage[], f: InboxMessageFilter): InboxMessage[] {
  const q = f.query.trim().toLowerCase();
  const kind = f.kind.trim().toLowerCase();
  return messages.filter((m) => {
    if (!messageMatchesHerd(m, f.herd)) return false;
    if (f.address) {
      if (f.addressInboxId && (m.inboxId ?? "") !== f.addressInboxId) return false;
      const isFrom = m.from === f.address;
      const isTo = m.to.includes(f.address);
      if (f.direction === "sent" && !isFrom) return false;
      if (f.direction === "received" && !isTo) return false;
      if (f.direction === "all" && !isFrom && !isTo) return false;
    }
    if (kind && kind !== "all" && m.kind !== kind) return false;
    if (!matchesState(m, f.state, f.address)) return false;
    if (q) {
      const hay = `${m.subject}\n${m.body}\n${m.from}\n${m.to.join(" ")}\n${m.id}\n${m.thread}`.toLowerCase();
      if (!hay.includes(q)) return false;
    }
    return true;
  });
}

/** Group messages by `(inboxId, thread)`, preserving chronological order within each thread and sorting threads newest-first. */
export function groupThreads(messages: InboxMessage[]): InboxThreadSummary[] {
  const byThread = new Map<string, InboxMessage[]>();
  for (const m of messages) {
    const key = `${m.inboxId ?? ""}:${m.thread}`;
    const arr = byThread.get(key);
    if (arr) arr.push(m);
    else byThread.set(key, [m]);
  }
  const summaries: InboxThreadSummary[] = [];
  for (const msgs of byThread.values()) {
    const sorted = [...msgs].sort((a, b) => a.createdSec - b.createdSec || a.id.localeCompare(b.id));
    const latest = sorted[sorted.length - 1];
    const participantsSet = new Set<string>();
    let hasUnanswered = false;
    let hasUnread = false;
    for (const m of sorted) {
      participantsSet.add(m.from);
      for (const r of m.to) participantsSet.add(r);
      if (m.unanswered) hasUnanswered = true;
      if (Object.values(m.recipientStates).includes("new")) hasUnread = true;
    }
    summaries.push({
      inboxId: sorted[0].inboxId ?? "",
      threadId: sorted[0].thread,
      subject: sorted[0].subject,
      messages: sorted,
      latest,
      participants: [...participantsSet],
      count: sorted.length,
      hasUnanswered,
      hasUnread,
    });
  }
  summaries.sort((a, b) => b.latest.createdSec - a.latest.createdSec || b.latest.id.localeCompare(a.latest.id));
  return summaries;
}

/** Filter `herd-inbox tick` delivery log events by herd and/or selected role address (+ optional inboxId). */
export function filterTicks(
  ticks: InboxTickEvent[],
  herd: string,
  address: string | null,
  addressInboxId?: string | null,
): InboxTickEvent[] {
  return ticks.filter((t) => {
    if (address) {
      if (t.address !== address) return false;
      if (addressInboxId && (t.inboxId ?? "") !== addressInboxId) return false;
    }
    if (herd && herd !== "all" && t.address && t.address !== "operator" && addressHerd(t.address) !== herd) {
      return false;
    }
    return true;
  });
}

/** Human-readable relative age (`5s`, `12m`, `3h`, `2d`). */
export function formatRelativeAge(epochSec: number, nowMs: number = Date.now()): string {
  if (!epochSec || epochSec <= 0) return "—";
  const s = Math.max(0, Math.round(nowMs / 1000 - epochSec));
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return `${Math.floor(s / 86400)}d`;
}

/** Compact UTC-style timestamp (`YYYY-MM-DD HH:MM:SS`) for message headers and timelines. */
export function formatTimestamp(epochSec: number): string {
  if (!epochSec || epochSec <= 0) return "—";
  const d = new Date(epochSec * 1000);
  const iso = d.toISOString();
  return `${iso.slice(0, 10)} ${iso.slice(11, 19)}`;
}
