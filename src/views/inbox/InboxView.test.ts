import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { mount, unmount, flushSync, tick } from "svelte";
import type { LocalHerdInboxSnapshot } from "../../ipc/fleet";

const h = vi.hoisted(() => ({
  localHerdInboxRead: vi.fn(),
}));

vi.mock("../../ipc/fleet", async (orig) => ({
  ...(await orig<typeof import("../../ipc/fleet")>()),
  localHerdInboxRead: h.localHerdInboxRead,
}));

import InboxView from "./InboxView.svelte";
import inboxSource from "./InboxView.svelte?raw";

const FIXTURE: LocalHerdInboxSnapshot = {
  inboxRoot: "/Users/test/.local/share/herd/inbox",
  exists: true,
  hasLocalHerds: true,
  localHerds: ["main", "hostfix"],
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
      oldestUnreadSec: 1796914000,
      lastActivitySec: 1796914100,
    },
    {
      address: "lead-dev@main",
      role: "lead-dev",
      herd: "main",
      sentCount: 1,
      sentByKind: { question: 1 },
      unreadCount: 0,
      openCount: 0,
      doneCount: 1,
      openQuestionsCount: 0,
      oldestUnreadSec: null,
      lastActivitySec: 1796914000,
    },
    {
      address: "pm-board-comms@hostfix",
      role: "pm-board-comms",
      herd: "hostfix",
      sentCount: 1,
      sentByKind: { update: 1 },
      unreadCount: 0,
      openCount: 1,
      doneCount: 0,
      openQuestionsCount: 0,
      oldestUnreadSec: null,
      lastActivitySec: 1796914200,
    },
  ],
  messages: [
    {
      id: "m-hostfix-1",
      thread: "t-hostfix",
      inReplyTo: null,
      from: "pm-board-comms@hostfix",
      to: ["orchestrator@hostfix"],
      kind: "update",
      subject: "Hostfix milestone recorded",
      body: "Logged hostfix rollout step.",
      priority: "normal",
      needsReply: false,
      createdSec: 1796914200,
      recipientStates: { "orchestrator@hostfix": "cur" },
      unanswered: false,
    },
    {
      id: "m-op-1",
      thread: "t-main-1",
      inReplyTo: "m-lead-1",
      from: "operator",
      to: ["lead-dev@main"],
      kind: "answer",
      subject: "Re: Gate check verdict",
      body: "Proceed with release PR check.",
      priority: "normal",
      needsReply: false,
      createdSec: 1796914100,
      recipientStates: { "lead-dev@main": "done" },
      unanswered: false,
    },
    {
      id: "m-lead-1",
      thread: "t-main-1",
      inReplyTo: null,
      from: "lead-dev@main",
      to: ["operator"],
      kind: "question",
      subject: "Gate check verdict",
      body: "Need decision on #34 before merge.",
      priority: "high",
      needsReply: true,
      createdSec: 1796914000,
      recipientStates: { operator: "new" },
      unanswered: true,
    },
  ],
  totalMessages: 3,
  truncated: false,
  ticks: [
    {
      timestamp: "2026-12-10 08:50:19",
      address: "lead-dev@main",
      detail: "nudged (1)",
      raw: "2026-12-10 08:50:19 lead-dev@main: nudged (1)",
    },
  ],
  readAtMs: Date.now(),
};

let app: ReturnType<typeof mount> | undefined;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    await tick();
  }
  flushSync();
}

beforeEach(() => {
  h.localHerdInboxRead.mockReset().mockResolvedValue(structuredClone(FIXTURE));
});

afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.replaceChildren();
});

describe("InboxView", () => {
  it("renders read-only Herd Inbox, per-role sent counts, and thread history without any write controls", async () => {
    app = mount(InboxView, { target: document.body, props: { active: true } });
    await settle();

    expect(document.querySelector('[data-testid="inbox-readonly-badge"]')?.textContent?.trim()).toBe("Read-only · Local herds");
    expect(document.querySelector('[data-testid="inbox-role-sent-lead-dev@main"]')?.textContent).toBe("sent 1");
    expect(document.querySelector('[data-testid="inbox-questions"]')?.textContent).toContain("Gate check verdict");

    // No write/compose controls in the DOM (strictly read-only).
    expect(document.querySelectorAll("textarea")).toHaveLength(0);
    expect(document.querySelectorAll("form")).toHaveLength(0);
    expect(inboxSource).not.toMatch(/\{@html|innerHTML/);

    // Click lead-dev@main card and filter to sent messages.
    document.querySelector<HTMLButtonElement>('[data-testid="inbox-role-lead-dev@main"]')!.click();
    flushSync();
    const dirSelect = document.querySelector<HTMLSelectElement>('[data-testid="inbox-filter-direction"]')!;
    dirSelect.value = "sent";
    dirSelect.dispatchEvent(new Event("change", { bubbles: true }));
    flushSync();

    const rows = document.querySelectorAll('[data-testid="inbox-list"] .ib-row');
    expect(rows).toHaveLength(1);
    expect(rows[0].textContent).toContain("Gate check verdict");
    expect(document.querySelector('[data-testid="inbox-detail-body"]')?.textContent).toContain("Need decision on #34");
    // Multi-message thread shows full timeline.
    expect(document.querySelectorAll('[data-testid="inbox-thread-timeline"] .ib-tl-item')).toHaveLength(2);

    // Delivery log tab displays tick.log entries.
    document.querySelector<HTMLButtonElement>('[data-testid="inbox-tab-ticks"]')!.click();
    flushSync();
    expect(document.querySelector('[data-testid="inbox-tick-0"]')?.textContent).toContain("nudged (1)");
  });

  it("focuses a local herd when focus prop changes and shows clean empty state when no inbox exists", async () => {
    app = mount(InboxView, { target: document.body, props: { active: true, focus: { herd: "hostfix-local", seq: 1 } } });
    await settle();

    const rows = document.querySelectorAll('[data-testid="inbox-list"] .ib-row');
    expect(rows).toHaveLength(1);
    expect(rows[0].textContent).toContain("Hostfix milestone recorded");

    unmount(app);
    h.localHerdInboxRead.mockResolvedValue({
      ...structuredClone(FIXTURE),
      exists: false,
      hasLocalHerds: false,
      localHerds: [],
      boxes: [],
      messages: [],
      totalMessages: 0,
      ticks: [],
    });
    app = mount(InboxView, { target: document.body, props: { active: true } });
    await settle();
    expect(document.querySelector('[data-testid="inbox-empty"]')?.textContent).toContain("read-only mode");
  });

  it("renders multi-inbox switcher pills and requests the focused inbox when switching or jumping from a fleet card", async () => {
    const multiSnap: LocalHerdInboxSnapshot = {
      ...structuredClone(FIXTURE),
      activeInboxId: "all",
      inboxes: [
        {
          id: "shared",
          root: "/Users/test/.local/share/herd/inbox",
          scope: "shared",
          exists: true,
          herds: ["main"],
          messageCount: 3,
          unreadCount: 1,
          openQuestionsCount: 1,
        },
        {
          id: "flutter",
          root: "/Users/test/herd-flutter/state/inbox",
          scope: "herd",
          exists: true,
          herds: ["flutter"],
          messageCount: 1,
          unreadCount: 0,
          openQuestionsCount: 0,
        },
      ],
      messages: [
        ...structuredClone(FIXTURE).messages.map((m) => ({ ...m, inboxId: "shared" })),
        {
          id: "m-flutter-1",
          inboxId: "flutter",
          thread: "t-flutter",
          inReplyTo: null,
          from: "orchestrator@flutter",
          to: ["scroll-builder@flutter"],
          kind: "update",
          subject: "Flutter task ready",
          body: "Build passed.",
          priority: "normal",
          needsReply: false,
          createdSec: 1796914300,
          recipientStates: { "scroll-builder@flutter": "cur" },
          unanswered: false,
        },
      ],
      totalMessages: 4,
    };
    const flutterOnly: LocalHerdInboxSnapshot = {
      ...multiSnap,
      activeInboxId: "flutter",
      inboxRoot: "/Users/test/herd-flutter/state/inbox",
      localHerds: ["flutter"],
      boxes: [],
      messages: multiSnap.messages.filter((m) => m.inboxId === "flutter"),
      totalMessages: 1,
      ticks: [],
    };
    h.localHerdInboxRead.mockImplementation(async (inboxId?: string | null) =>
      inboxId === "flutter" ? structuredClone(flutterOnly) : structuredClone(multiSnap),
    );

    app = mount(InboxView, { target: document.body, props: { active: true } });
    await settle();

    expect(document.querySelector('[data-testid="inbox-switcher"]')).not.toBeNull();
    expect(document.querySelector('[data-testid="inbox-select-all"]')).not.toBeNull();
    expect(document.querySelector('[data-testid="inbox-select-flutter"]')?.textContent).toContain("flutter");
    expect(document.querySelector('[data-testid="inbox-tag-msg-m-flutter-1"]')?.textContent).toBe("flutter");

    document.querySelector<HTMLButtonElement>('[data-testid="inbox-select-flutter"]')!.click();
    await settle();
    expect(h.localHerdInboxRead).toHaveBeenLastCalledWith("flutter");
    const rows = document.querySelectorAll('[data-testid="inbox-list"] .ib-row');
    expect(rows).toHaveLength(1);
    expect(rows[0].textContent).toContain("Flutter task ready");
  });
});
