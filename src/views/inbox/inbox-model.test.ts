import { describe, it, expect } from "vitest";
import type { InboxMessage, LocalHerdInboxSnapshot } from "../../ipc/fleet";
import {
  extractHerds,
  filterBoxesByHerd,
  filterMessages,
  filterTicks,
  groupThreads,
  resolveHerdFocus,
} from "./inbox-model";

const SNAP: LocalHerdInboxSnapshot = {
  inboxRoot: "/Users/test/.local/share/herd/inbox",
  exists: true,
  hasLocalHerds: true,
  localHerds: ["main", "review"],
  boxes: [
    {
      address: "operator",
      role: "operator",
      herd: "",
      sentCount: 1,
      sentByKind: { answer: 1 },
      unreadCount: 1,
      openCount: 0,
      doneCount: 0,
      openQuestionsCount: 1,
      oldestUnreadSec: 1000,
      lastActivitySec: 1200,
    },
    {
      address: "lead-dev@main",
      role: "lead-dev",
      herd: "main",
      sentCount: 1,
      sentByKind: { question: 1 },
      unreadCount: 0,
      openCount: 0,
      doneCount: 0,
      openQuestionsCount: 0,
      oldestUnreadSec: null,
      lastActivitySec: 1000,
    },
    {
      address: "orchestrator@review",
      role: "orchestrator",
      herd: "review",
      sentCount: 1,
      sentByKind: { update: 1 },
      unreadCount: 0,
      openCount: 1,
      doneCount: 0,
      openQuestionsCount: 0,
      oldestUnreadSec: null,
      lastActivitySec: 1300,
    },
  ],
  messages: [
    {
      id: "m3",
      thread: "t2",
      inReplyTo: null,
      from: "orchestrator@review",
      to: ["operator"],
      kind: "update",
      subject: "Review started",
      body: "Checking PR #12",
      priority: "normal",
      needsReply: false,
      createdSec: 1300,
      recipientStates: { operator: "cur" },
      unanswered: false,
    },
    {
      id: "m2",
      thread: "t1",
      inReplyTo: "m1",
      from: "operator",
      to: ["lead-dev@main"],
      kind: "answer",
      subject: "Re: Approve deploy?",
      body: "Approved",
      priority: "normal",
      needsReply: false,
      createdSec: 1200,
      recipientStates: { "lead-dev@main": "done" },
      unanswered: false,
    },
    {
      id: "m1",
      thread: "t1",
      inReplyTo: null,
      from: "lead-dev@main",
      to: ["operator"],
      kind: "question",
      subject: "Approve deploy?",
      body: "Ready for release",
      priority: "high",
      needsReply: true,
      createdSec: 1000,
      recipientStates: { operator: "new" },
      unanswered: true,
    },
  ],
  totalMessages: 3,
  truncated: false,
  ticks: [
    { timestamp: "2026-12-10 08:10:00", address: "orchestrator@review", detail: "nudged (1)", raw: "r1" },
    { timestamp: "2026-12-10 08:05:00", address: "lead-dev@main", detail: "agent idle", raw: "r2" },
  ],
  readAtMs: 1700000000000,
};

describe("inbox-model", () => {
  it("extracts herds and resolves -local focus suffixes", () => {
    const herds = extractHerds(SNAP);
    expect(herds).toEqual(["main", "review"]);
    expect(resolveHerdFocus("main", herds)).toBe("main");
    expect(resolveHerdFocus("main-local", herds)).toBe("main");
    expect(resolveHerdFocus("unknown", herds)).toBe("all");
  });

  it("filters boxes by herd while keeping operator", () => {
    expect(filterBoxesByHerd(SNAP.boxes, "main").map((b) => b.address)).toEqual(["operator", "lead-dev@main"]);
    expect(filterBoxesByHerd(SNAP.boxes, "all")).toHaveLength(3);
  });

  it("filters messages by herd, role direction, kind, state, and search text", () => {
    const base = { herd: "all", address: null, direction: "all" as const, kind: "all", state: "all" as const, query: "" };
    expect(filterMessages(SNAP.messages, { ...base, herd: "review" }).map((m) => m.id)).toEqual(["m3"]);
    expect(filterMessages(SNAP.messages, { ...base, address: "lead-dev@main", direction: "sent" }).map((m) => m.id)).toEqual(["m1"]);
    expect(filterMessages(SNAP.messages, { ...base, address: "lead-dev@main", direction: "received" }).map((m) => m.id)).toEqual(["m2"]);
    expect(filterMessages(SNAP.messages, { ...base, state: "unanswered" }).map((m) => m.id)).toEqual(["m1"]);
    expect(filterMessages(SNAP.messages, { ...base, query: "PR #12" }).map((m) => m.id)).toEqual(["m3"]);
  });

  it("groups messages chronologically within threads and sorts threads newest-first", () => {
    const grouped = groupThreads(SNAP.messages);
    expect(grouped.map((g) => g.threadId)).toEqual(["t2", "t1"]);
    expect(grouped[1].messages.map((m: InboxMessage) => m.id)).toEqual(["m1", "m2"]);
    expect(grouped[1].hasUnanswered).toBe(true);
    expect(grouped[1].hasUnread).toBe(true);
  });

  it("filters tick delivery logs by herd and address", () => {
    expect(filterTicks(SNAP.ticks, "main", null).map((t) => t.address)).toEqual(["lead-dev@main"]);
    expect(filterTicks(SNAP.ticks, "all", "orchestrator@review").map((t) => t.address)).toEqual(["orchestrator@review"]);
  });

  it("keeps threads and role filters scoped by inboxId when multiple inboxes are merged", () => {
    const sharedMsg: InboxMessage = { ...SNAP.messages[2], inboxId: "shared", thread: "t-same", id: "ms1" };
    const flutterMsg: InboxMessage = {
      ...SNAP.messages[2],
      inboxId: "flutter",
      thread: "t-same",
      id: "mf1",
      from: "orchestrator@flutter",
      to: ["operator"],
      subject: "Flutter thread",
    };
    const grouped = groupThreads([sharedMsg, flutterMsg]);
    expect(grouped).toHaveLength(2);
    expect(grouped.map((g) => g.inboxId).sort()).toEqual(["flutter", "shared"]);

    const base = { herd: "all", address: "operator", direction: "received" as const, kind: "all", state: "all" as const, query: "" };
    expect(filterMessages([sharedMsg, flutterMsg], { ...base, addressInboxId: "flutter" }).map((m) => m.id)).toEqual(["mf1"]);
  });
});
