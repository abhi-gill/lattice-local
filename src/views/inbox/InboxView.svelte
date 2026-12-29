<script lang="ts">
  // Strictly read-only Herd Inbox viewer: displays every message each role sent, per-box states
  // (unread / open / done / unanswered questions), full thread conversations, and herd-inbox tick
  // delivery activity across shared, per-herd (e.g. ~/herd-flutter/state/inbox), and named inboxes.
  import { onDestroy, untrack } from "svelte";
  import { uiBusy } from "../shell/ui-busy.svelte";
  import {
    localHerdInboxRead,
    type InboxBoxSummary,
    type InboxMessage,
    type LocalHerdInboxSnapshot,
  } from "../../ipc/fleet";
  import {
    extractHerds,
    filterBoxesByHerd,
    filterMessages,
    filterTicks,
    formatRelativeAge,
    formatTimestamp,
    groupThreads,
    messageMatchesHerd,
    overallMessageState,
    resolveHerdFocus,
    type InboxDirection,
    type InboxStateFilter,
    type InboxThreadSummary,
  } from "./inbox-model";

  let {
    active = false,
    focus = null,
  }: {
    active?: boolean;
    focus?: { herd: string; inboxId?: string | null; seq: number } | null;
  } = $props();

  const POLL_MS = 5000;
  const KINDS = ["all", "update", "question", "answer", "task", "alert", "fyi"] as const;

  let snap = $state<LocalHerdInboxSnapshot | null>(null);
  let ipcError = $state<string | null>(null);
  let loading = $state(false);
  let manualLoading = $state(false);
  let now = $state(Date.now());

  let selectedInbox = $state<string | null>(null);
  let selectedHerd = $state("all");
  let selectedAddress = $state<{ inboxId: string; address: string } | null>(null);
  let direction = $state<InboxDirection>("all");
  let kindFilter = $state("all");
  let stateFilter = $state<InboxStateFilter>("all");
  let query = $state("");
  let viewMode = $state<"messages" | "threads" | "ticks">("messages");
  let selectedMessageKey = $state<string | null>(null);
  let selectedThreadKey = $state<string | null>(null);

  let lastFocusSeq = $state(-1);
  let pendingFocusHerd = $state<string | null>(null);

  const msgKey = (m: InboxMessage): string => `${m.inboxId ?? ""}:${m.id}`;
  const threadKey = (m: InboxMessage): string => `${m.inboxId ?? ""}:${m.thread}`;

  async function load(manual: boolean, targetInbox?: string | null, force = false): Promise<void> {
    if (loading && !force) return;
    loading = true;
    if (manual) manualLoading = true;
    const reqInbox = targetInbox !== undefined ? targetInbox : selectedInbox;
    try {
      const next = await localHerdInboxRead(reqInbox);
      // Ignore stale responses if the user switched inbox mid-flight.
      if (targetInbox !== undefined && selectedInbox !== targetInbox) {
        return;
      }
      snap = next;
      if (selectedInbox === null && next.activeInboxId) {
        selectedInbox = next.activeInboxId;
      }
      now = Date.now();
      ipcError = null;
      if (pendingFocusHerd !== null) {
        const herds = extractHerds(next);
        selectedHerd = resolveHerdFocus(pendingFocusHerd, herds);
        selectedAddress = null;
        pendingFocusHerd = null;
      }
    } catch (e) {
      ipcError = e instanceof Error ? e.message : String(e);
    } finally {
      loading = false;
      manualLoading = false;
    }
  }

  $effect(() => {
    uiBusy.set("inbox", manualLoading);
  });
  onDestroy(() => uiBusy.set("inbox", false));

  $effect(() => {
    if (!active) return;
    untrack(() => void load(false));
    const id = setInterval(() => {
      now = Date.now();
      void load(false);
    }, POLL_MS);
    return () => clearInterval(id);
  });

  $effect(() => {
    const f = focus;
    if (!f) return;
    untrack(() => {
      if (f.seq === lastFocusSeq) return;
      lastFocusSeq = f.seq;
      const desiredInbox = f.inboxId ?? null;
      if (desiredInbox && desiredInbox !== selectedInbox) {
        selectedInbox = desiredInbox;
        selectedAddress = null;
        selectedMessageKey = null;
        selectedThreadKey = null;
        pendingFocusHerd = f.herd;
        void load(true, desiredInbox, true);
      } else if (snap) {
        selectedHerd = resolveHerdFocus(f.herd, extractHerds(snap));
        selectedAddress = null;
      } else {
        pendingFocusHerd = f.herd;
      }
    });
  });

  const inboxes = $derived(snap?.inboxes ?? []);
  const multiInbox = $derived((snap?.activeInboxId === "all") && inboxes.length > 1);
  const herds = $derived(snap ? extractHerds(snap) : []);
  const visibleBoxes = $derived(snap ? filterBoxesByHerd(snap.boxes, selectedHerd) : []);
  const herdMessages = $derived(
    snap ? snap.messages.filter((m) => messageMatchesHerd(m, selectedHerd)) : [],
  );
  const openQuestions = $derived(herdMessages.filter((m) => m.unanswered));

  const filteredMessages = $derived(
    snap
      ? filterMessages(snap.messages, {
          herd: selectedHerd,
          address: selectedAddress?.address ?? null,
          addressInboxId: selectedAddress?.inboxId ?? null,
          direction,
          kind: kindFilter,
          state: stateFilter,
          query,
        })
      : [],
  );

  const threads = $derived(groupThreads(filteredMessages));
  const filteredTicks = $derived(
    snap
      ? filterTicks(snap.ticks, selectedHerd, selectedAddress?.address ?? null, selectedAddress?.inboxId ?? null)
      : [],
  );

  const totalThreads = $derived(groupThreads(herdMessages).length);
  const totalUnread = $derived(visibleBoxes.reduce((acc, b) => acc + b.unreadCount, 0));

  const selectedMessage = $derived.by((): InboxMessage | null => {
    if (viewMode === "threads") {
      const t = threads.find((x) => `${x.inboxId}:${x.threadId}` === selectedThreadKey) ?? threads[0];
      if (!t) return null;
      if (selectedMessageKey) {
        const hit = t.messages.find((m) => msgKey(m) === selectedMessageKey);
        if (hit) return hit;
      }
      return t.latest;
    }
    if (selectedMessageKey) {
      const hit = filteredMessages.find((m) => msgKey(m) === selectedMessageKey);
      if (hit) return hit;
    }
    return filteredMessages[0] ?? null;
  });

  const activeThreadMessages = $derived.by((): InboxMessage[] => {
    if (!snap || !selectedMessage) return [];
    const targetKey = threadKey(selectedMessage);
    return snap.messages
      .filter((m) => threadKey(m) === targetKey)
      .sort((a, b) => a.createdSec - b.createdSec || a.id.localeCompare(b.id));
  });

  function selectInbox(id: string): void {
    selectedInbox = id;
    selectedHerd = "all";
    selectedAddress = null;
    selectedMessageKey = null;
    selectedThreadKey = null;
    void load(true, id, true);
  }

  function selectHerd(h: string): void {
    selectedHerd = h;
    if (
      selectedAddress &&
      !filterBoxesByHerd(snap?.boxes ?? [], h).some(
        (b) => b.address === selectedAddress?.address && (b.inboxId ?? "") === selectedAddress?.inboxId,
      )
    ) {
      selectedAddress = null;
    }
    selectedMessageKey = null;
    selectedThreadKey = null;
  }

  function toggleAddress(box: { inboxId?: string; address: string }): void {
    const id = box.inboxId ?? "";
    if (selectedAddress && selectedAddress.address === box.address && selectedAddress.inboxId === id) {
      selectedAddress = null;
      direction = "all";
    } else {
      selectedAddress = { inboxId: id, address: box.address };
    }
    selectedMessageKey = null;
    selectedThreadKey = null;
  }

  function clearFilters(): void {
    selectedAddress = null;
    direction = "all";
    kindFilter = "all";
    stateFilter = "all";
    query = "";
  }

  function jumpToQuestion(m: InboxMessage): void {
    clearFilters();
    viewMode = "messages";
    selectedMessageKey = msgKey(m);
    selectedThreadKey = threadKey(m);
  }

  function selectThread(t: InboxThreadSummary): void {
    selectedThreadKey = `${t.inboxId}:${t.threadId}`;
    selectedMessageKey = msgKey(t.latest);
  }

  function sentSummaryParts(b: InboxBoxSummary): Array<[string, number]> {
    return Object.entries(b.sentByKind).sort((a, c) => c[1] - a[1] || a[0].localeCompare(c[0]));
  }
</script>

<div class="inbox-cc" data-testid="inbox-view">
  <header class="ib-chrome">
    <h2 class="ib-title">Herd Inbox</h2>
    <span class="ib-badge readonly" data-testid="inbox-readonly-badge" title="Local herd inbox viewer is strictly read-only">Read-only · Local herds</span>
    {#if snap}
      <span class="ib-sub" data-testid="inbox-summary">
        {herdMessages.length} msg{herdMessages.length === 1 ? "" : "s"}{snap.truncated ? ` (of ${snap.totalMessages})` : ""}
        · {totalThreads} thread{totalThreads === 1 ? "" : "s"}
        · {totalUnread} unread
        · {openQuestions.length} open question{openQuestions.length === 1 ? "" : "s"}
      </span>
    {/if}
    <span class="ib-spacer"></span>
    {#if snap}<span class="ib-ts" data-testid="inbox-updated">updated {formatRelativeAge(Math.floor(snap.readAtMs / 1000), now)} ago</span>{/if}
    <button type="button" class="ib-btn" onclick={() => void load(true)} disabled={loading} data-testid="inbox-refresh">↻ Refresh</button>
  </header>

  {#if ipcError}
    <div class="ib-banner err" data-testid="inbox-error">Could not read local herd inbox: {ipcError}</div>
  {/if}

  {#if snap && inboxes.length > 0}
    <div class="ib-inboxes" role="group" aria-label="Select inbox" data-testid="inbox-switcher">
      <span class="ib-section-title">Inbox</span>
      {#if inboxes.length > 1}
        <button
          type="button"
          class="ib-pill"
          class:active={(snap.activeInboxId ?? selectedInbox) === "all"}
          onclick={() => selectInbox("all")}
          data-testid="inbox-select-all"
        >All inboxes ({inboxes.reduce((acc, i) => acc + i.messageCount, 0)})</button>
      {/if}
      {#each inboxes as ib (ib.id)}
        <button
          type="button"
          class="ib-pill"
          class:active={(snap.activeInboxId ?? selectedInbox) === ib.id}
          onclick={() => selectInbox(ib.id)}
          title={ib.root}
          data-testid="inbox-select-{ib.id}"
        >
          {ib.id}
          {#if ib.scope !== "shared"}<span class="ib-scope-tag">{ib.scope}</span>{/if}
          <span class="ib-dim">({ib.messageCount})</span>
          {#if ib.unreadCount > 0}<span class="ib-chip new">{ib.unreadCount} new</span>{/if}
        </button>
      {/each}
    </div>
  {/if}

  {#if !snap && !ipcError}
    <p class="ib-empty">Reading local herd inbox…</p>
  {:else if snap && !snap.exists}
    <div class="ib-empty" data-testid="inbox-empty">
      <p>No local herd inbox activity yet at <code>{snap.inboxRoot}</code>.</p>
      <p class="ib-dim">
        {#if snap.hasLocalHerds}
          Local herds detected ({snap.localHerds.join(", ")}), but no <code>herd-inbox</code> messages have been sent yet.
        {:else}
          Herd Inbox displays local herd messages and role activity in read-only mode once local herds send mail with <code>herd-inbox</code>.
        {/if}
      </p>
    </div>
  {:else if snap}
    {#if herds.length > 0}
      <div class="ib-herds" role="group" aria-label="Filter by local herd">
        <button
          type="button"
          class="ib-pill"
          class:active={selectedHerd === "all"}
          onclick={() => selectHerd("all")}
          data-testid="inbox-herd-all"
        >All herds ({snap.messages.length})</button>
        {#each herds as h (h)}
          <button
            type="button"
            class="ib-pill"
            class:active={selectedHerd === h}
            onclick={() => selectHerd(h)}
            data-testid="inbox-herd-{h}"
          >{h}</button>
        {/each}
      </div>
    {/if}

    {#if visibleBoxes.length > 0}
      <section class="ib-roles" aria-label="Role activity and mailbox counts" data-testid="inbox-roles">
        <div class="ib-section-head">
          <span class="ib-section-title">Role activity — sent &amp; mailbox</span>
          {#if selectedAddress}
            <button type="button" class="ib-link" onclick={() => toggleAddress(selectedAddress!)} data-testid="inbox-clear-role">
              showing {selectedAddress.address}{#if multiInbox && selectedAddress.inboxId} ({selectedAddress.inboxId}){/if} · clear
            </button>
          {/if}
        </div>
        <div class="ib-role-grid">
          {#each visibleBoxes as box (`${box.inboxId ?? ""}:${box.address}`)}
            <button
              type="button"
              class="ib-role-card"
              class:active={selectedAddress?.address === box.address && selectedAddress?.inboxId === (box.inboxId ?? "")}
              onclick={() => toggleAddress(box)}
              data-testid="inbox-role-{box.address}"
            >
              <div class="ib-role-top">
                <span class="ib-role-addr">{box.address}</span>
                {#if multiInbox && box.inboxId}<span class="ib-chip inbox-tag" data-testid="inbox-tag-role-{box.address}-{box.inboxId}">{box.inboxId}</span>{/if}
                {#if box.lastActivitySec}
                  <span class="ib-role-age">{formatRelativeAge(box.lastActivitySec, now)}</span>
                {/if}
              </div>
              <div class="ib-role-counts">
                <span class="ib-sent-count" data-testid="inbox-role-sent-{box.address}">sent {box.sentCount}</span>
                {#if box.unreadCount > 0}<span class="ib-chip new">{box.unreadCount} new</span>{/if}
                {#if box.openCount > 0}<span class="ib-chip cur">{box.openCount} open</span>{/if}
                {#if box.doneCount > 0}<span class="ib-chip done">{box.doneCount} done</span>{/if}
                {#if box.openQuestionsCount > 0}<span class="ib-chip warn">? {box.openQuestionsCount}</span>{/if}
              </div>
              {#if box.sentCount > 0}
                <div class="ib-role-kinds">
                  {#each sentSummaryParts(box) as [k, n] (k)}
                    <span class="ib-kind-mini">{k} {n}</span>
                  {/each}
                </div>
              {/if}
            </button>
          {/each}
        </div>
      </section>
    {/if}

    {#if openQuestions.length > 0}
      <section class="ib-questions" aria-label="Unanswered questions" data-testid="inbox-questions">
        <span class="ib-q-label">Waiting on reply ({openQuestions.length})</span>
        <div class="ib-q-list">
          {#each openQuestions.slice(0, 6) as q (`${q.inboxId ?? ""}:${q.id}`)}
            <button type="button" class="ib-q-item" onclick={() => jumpToQuestion(q)} data-testid="inbox-question-{q.id}">
              <span class="ib-mono">{q.from} → {q.to.join(", ")}</span>
              <span class="ib-q-subj">{q.subject}</span>
              <span class="ib-dim">{formatRelativeAge(q.createdSec, now)}</span>
            </button>
          {/each}
        </div>
      </section>
    {/if}

    <div class="ib-main">
      <div class="ib-list-pane">
        <div class="ib-toolbar">
          <div class="ib-tabs" role="tablist" aria-label="Inbox activity view">
            <button
              type="button"
              role="tab"
              aria-selected={viewMode === "messages"}
              class:active={viewMode === "messages"}
              onclick={() => (viewMode = "messages")}
              data-testid="inbox-tab-messages"
            >Messages ({filteredMessages.length})</button>
            <button
              type="button"
              role="tab"
              aria-selected={viewMode === "threads"}
              class:active={viewMode === "threads"}
              onclick={() => (viewMode = "threads")}
              data-testid="inbox-tab-threads"
            >Threads ({threads.length})</button>
            <button
              type="button"
              role="tab"
              aria-selected={viewMode === "ticks"}
              class:active={viewMode === "ticks"}
              onclick={() => (viewMode = "ticks")}
              data-testid="inbox-tab-ticks"
            >Delivery log ({filteredTicks.length})</button>
          </div>

          {#if viewMode !== "ticks"}
            <div class="ib-filters">
              {#if selectedAddress}
                <select bind:value={direction} aria-label="Direction filter" data-testid="inbox-filter-direction">
                  <option value="all">Sent + Received</option>
                  <option value="sent">Sent by {selectedAddress.address}</option>
                  <option value="received">To {selectedAddress.address}</option>
                </select>
              {/if}
              <select bind:value={kindFilter} aria-label="Kind filter" data-testid="inbox-filter-kind">
                {#each KINDS as k (k)}
                  <option value={k}>{k === "all" ? "All kinds" : k}</option>
                {/each}
              </select>
              <select bind:value={stateFilter} aria-label="State filter" data-testid="inbox-filter-state">
                <option value="all">All states</option>
                <option value="new">Unread (new)</option>
                <option value="cur">Open (cur)</option>
                <option value="done">Closed (done)</option>
                <option value="unanswered">Unanswered ?</option>
              </select>
              <input
                type="search"
                bind:value={query}
                placeholder="Search subject, body, role…"
                aria-label="Search inbox activity"
                data-testid="inbox-search"
              />
            </div>
          {/if}
        </div>

        <div class="ib-list" data-testid="inbox-list">
          {#if viewMode === "messages"}
            {#if filteredMessages.length === 0}
              <p class="ib-empty">No messages match the current filters.</p>
            {:else}
              {#each filteredMessages as m (`${m.inboxId ?? ""}:${m.id}`)}
                {@const st = overallMessageState(m)}
                <button
                  type="button"
                  class="ib-row"
                  class:active={selectedMessage ? msgKey(selectedMessage) === msgKey(m) : false}
                  onclick={() => {
                    selectedMessageKey = msgKey(m);
                    selectedThreadKey = threadKey(m);
                  }}
                  data-testid="inbox-msg-{m.id}"
                >
                  <div class="ib-row-top">
                    <span class="ib-kind kind-{m.kind}">{m.kind}</span>
                    {#if multiInbox && m.inboxId}<span class="ib-chip inbox-tag" data-testid="inbox-tag-msg-{m.id}">{m.inboxId}</span>{/if}
                    {#if m.priority === "high"}<span class="ib-chip warn">high</span>{/if}
                    {#if m.unanswered}<span class="ib-chip warn">waiting reply</span>{/if}
                    <span class="ib-chip {st}">{st}</span>
                    <span class="ib-spacer"></span>
                    <span class="ib-dim">{formatRelativeAge(m.createdSec, now)}</span>
                  </div>
                  <div class="ib-row-route">
                    <span class="ib-from">{m.from}</span>
                    <span class="ib-dim">→</span>
                    <span class="ib-to">{m.to.join(", ") || "—"}</span>
                  </div>
                  <div class="ib-row-subj">{m.subject}</div>
                  {#if m.body}
                    <div class="ib-row-snippet">{m.body}</div>
                  {/if}
                </button>
              {/each}
            {/if}
          {:else if viewMode === "threads"}
            {#if threads.length === 0}
              <p class="ib-empty">No threads match the current filters.</p>
            {:else}
              {#each threads as t (`${t.inboxId}:${t.threadId}`)}
                <button
                  type="button"
                  class="ib-row"
                  class:active={selectedMessage ? threadKey(selectedMessage) === `${t.inboxId}:${t.threadId}` : false}
                  onclick={() => selectThread(t)}
                  data-testid="inbox-thread-{t.threadId}"
                >
                  <div class="ib-row-top">
                    <span class="ib-chip">{t.count} msg{t.count === 1 ? "" : "s"}</span>
                    {#if multiInbox && t.inboxId}<span class="ib-chip inbox-tag">{t.inboxId}</span>{/if}
                    {#if t.hasUnanswered}<span class="ib-chip warn">open ?</span>{/if}
                    {#if t.hasUnread}<span class="ib-chip new">unread</span>{/if}
                    <span class="ib-spacer"></span>
                    <span class="ib-dim">{formatRelativeAge(t.latest.createdSec, now)}</span>
                  </div>
                  <div class="ib-row-subj">{t.subject}</div>
                  <div class="ib-row-route ib-dim">{t.participants.join(" · ")}</div>
                </button>
              {/each}
            {/if}
          {:else}
            {#if filteredTicks.length === 0}
              <p class="ib-empty">No delivery nudges logged in <code>tick.log</code>.</p>
            {:else}
              {#each filteredTicks as tk, idx (idx)}
                <div class="ib-tick-row" data-testid="inbox-tick-{idx}">
                  <span class="ib-mono ib-dim">{tk.timestamp || "—"}</span>
                  {#if multiInbox && tk.inboxId}<span class="ib-chip inbox-tag">{tk.inboxId}</span>{/if}
                  {#if tk.address}<span class="ib-from">{tk.address}</span>{/if}
                  <span class="ib-tick-detail">{tk.detail}</span>
                </div>
              {/each}
            {/if}
          {/if}
        </div>
      </div>

      <aside class="ib-detail" aria-label="Selected message and thread" data-testid="inbox-detail">
        {#if !selectedMessage}
          <p class="ib-empty">Select a message or thread to inspect its full contents.</p>
        {:else}
          <div class="ib-detail-head">
            <div class="ib-detail-badges">
              <span class="ib-kind kind-{selectedMessage.kind}">{selectedMessage.kind}</span>
              {#if multiInbox && selectedMessage.inboxId}<span class="ib-chip inbox-tag">{selectedMessage.inboxId}</span>{/if}
              {#if selectedMessage.priority === "high"}<span class="ib-chip warn">high priority</span>{/if}
              {#if selectedMessage.unanswered}<span class="ib-chip warn">reply expected</span>{/if}
            </div>
            <h3 class="ib-detail-subj">{selectedMessage.subject}</h3>
            <div class="ib-detail-meta">
              <div><span class="ib-dim">From:</span> <strong class="ib-mono">{selectedMessage.from}</strong></div>
              <div class="ib-detail-rcpts">
                <span class="ib-dim">To:</span>
                {#each selectedMessage.to as rcpt (rcpt)}
                  {@const rState = selectedMessage.recipientStates[rcpt]}
                  <span class="ib-rcpt-pill">
                    <span class="ib-mono">{rcpt}</span>
                    {#if rState}<span class="ib-chip {rState}">{rState}</span>{/if}
                  </span>
                {/each}
              </div>
              <div class="ib-detail-ids ib-mono ib-dim">
                <span>{formatTimestamp(selectedMessage.createdSec)} UTC</span>
                <span>id {selectedMessage.id}</span>
                <span>thread {selectedMessage.thread}</span>
                {#if selectedMessage.inReplyTo}<span>re {selectedMessage.inReplyTo}</span>{/if}
              </div>
            </div>
          </div>

          <pre class="ib-detail-body" data-testid="inbox-detail-body">{selectedMessage.body}</pre>

          {#if activeThreadMessages.length > 1}
            <section class="ib-thread-tl" aria-label="Thread history" data-testid="inbox-thread-timeline">
              <div class="ib-section-title">Thread ({activeThreadMessages.length} messages)</div>
              {#each activeThreadMessages as tm (`${tm.inboxId ?? ""}:${tm.id}`)}
                <button
                  type="button"
                  class="ib-tl-item"
                  class:active={msgKey(tm) === msgKey(selectedMessage)}
                  onclick={() => (selectedMessageKey = msgKey(tm))}
                  data-testid="inbox-tl-{tm.id}"
                >
                  <div class="ib-tl-head">
                    <span class="ib-kind kind-{tm.kind}">{tm.kind}</span>
                    <span class="ib-mono">{tm.from} → {tm.to.join(", ")}</span>
                    <span class="ib-spacer"></span>
                    <span class="ib-dim">{formatTimestamp(tm.createdSec)}</span>
                  </div>
                  <div class="ib-tl-body">{tm.body}</div>
                </button>
              {/each}
            </section>
          {/if}
        {/if}
      </aside>
    </div>
  {/if}
</div>

<style>
  .inbox-cc {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    overflow: hidden;
    background: var(--bg);
    color: var(--fg);
  }
  .ib-chrome {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 14px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-side);
    flex-wrap: wrap;
  }
  .ib-title {
    margin: 0;
    font-size: 1.05em;
    font-weight: 650;
  }
  .ib-badge {
    font-size: 0.7em;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    padding: 1px 7px;
    border-radius: 999px;
    border: 1px solid var(--accent);
    color: var(--accent);
  }
  .ib-sub {
    font-size: 0.8em;
    color: var(--fg-dim);
    font-family: var(--font-mono);
  }
  .ib-spacer {
    flex: 1;
  }
  .ib-ts {
    font-size: 0.75em;
    color: var(--fg-dim);
  }
  .ib-btn {
    font: inherit;
    font-size: 0.8em;
    padding: 2px 10px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    color: var(--fg);
    cursor: pointer;
  }
  .ib-btn:hover:not(:disabled) {
    border-color: var(--accent);
  }
  .ib-btn:disabled {
    opacity: 0.55;
    cursor: default;
  }
  .ib-banner.err {
    padding: 6px 14px;
    font-size: 0.8em;
    color: var(--danger);
    border-bottom: 1px solid var(--border);
    background: var(--panel-elev);
  }
  .ib-empty {
    padding: 20px;
    color: var(--fg-dim);
    text-align: center;
    margin: 0;
  }
  .ib-dim {
    color: var(--fg-dim);
  }
  .ib-mono {
    font-family: var(--font-mono);
    font-size: 0.85em;
  }
  .ib-inboxes,
  .ib-herds {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 7px 14px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-side);
    overflow-x: auto;
  }
  .ib-scope-tag {
    font-size: 0.85em;
    color: var(--accent);
    margin-left: 3px;
  }
  .ib-chip.inbox-tag {
    font-family: var(--font-mono);
    color: var(--accent);
    border-color: var(--accent);
  }
  .ib-pill {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font: inherit;
    font-size: 0.78em;
    padding: 2px 10px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--fg-dim);
    cursor: pointer;
    white-space: nowrap;
  }
  .ib-pill.active {
    color: var(--fg);
    border-color: var(--accent);
    background: var(--row-active);
    font-weight: 600;
  }
  .ib-roles {
    padding: 8px 14px;
    border-bottom: 1px solid var(--border);
    background: var(--bg);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .ib-section-head {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .ib-section-title {
    font-size: 0.72em;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--fg-dim);
    font-weight: 600;
  }
  .ib-link {
    font: inherit;
    font-size: 0.76em;
    border: 0;
    background: none;
    color: var(--accent);
    cursor: pointer;
    padding: 0;
  }
  .ib-role-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(215px, 1fr));
    gap: 6px;
    max-height: 154px;
    overflow-y: auto;
  }
  .ib-role-card {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 6px 9px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-side);
    color: var(--fg);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .ib-role-card:hover {
    background: var(--row-hover);
    border-color: var(--accent);
  }
  .ib-role-card.active {
    background: var(--row-active);
    border-color: var(--accent);
  }
  .ib-role-top {
    display: flex;
    align-items: baseline;
    gap: 6px;
  }
  .ib-role-addr {
    font-family: var(--font-mono);
    font-size: 0.8em;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ib-role-age {
    margin-left: auto;
    font-size: 0.72em;
    color: var(--fg-dim);
  }
  .ib-role-counts {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px;
    font-size: 0.74em;
  }
  .ib-sent-count {
    font-weight: 600;
    color: var(--fg);
  }
  .ib-role-kinds {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    font-size: 0.7em;
    color: var(--fg-dim);
    font-family: var(--font-mono);
  }
  .ib-kind-mini {
    padding: 0 4px;
    border-radius: 4px;
    background: var(--panel-elev);
  }
  .ib-questions {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 14px;
    border-bottom: 1px solid var(--border);
    background: var(--panel-elev);
    overflow-x: auto;
  }
  .ib-q-label {
    font-size: 0.74em;
    font-weight: 650;
    color: var(--warn);
    white-space: nowrap;
  }
  .ib-q-list {
    display: flex;
    gap: 6px;
    overflow-x: auto;
  }
  .ib-q-item {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 2px 8px;
    border: 1px solid var(--warn);
    border-radius: 5px;
    background: var(--bg-side);
    color: var(--fg);
    font: inherit;
    font-size: 0.76em;
    cursor: pointer;
    white-space: nowrap;
  }
  .ib-q-subj {
    max-width: 240px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .ib-main {
    display: grid;
    grid-template-columns: minmax(320px, 44%) minmax(0, 1fr);
    flex: 1;
    min-height: 0;
  }
  .ib-list-pane {
    display: flex;
    flex-direction: column;
    min-height: 0;
    border-right: 1px solid var(--border);
  }
  .ib-toolbar {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 10px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-side);
  }
  .ib-tabs {
    display: flex;
    gap: 4px;
  }
  .ib-tabs button {
    font: inherit;
    font-size: 0.78em;
    padding: 3px 9px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    color: var(--fg-dim);
    cursor: pointer;
  }
  .ib-tabs button.active {
    color: var(--fg);
    border-color: var(--accent);
    background: var(--row-active);
    font-weight: 600;
  }
  .ib-filters {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }
  .ib-filters select,
  .ib-filters input {
    font: inherit;
    font-size: 0.78em;
    padding: 3px 7px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    color: var(--fg);
  }
  .ib-filters input {
    flex: 1;
    min-width: 120px;
  }
  .ib-list {
    flex: 1;
    overflow-y: auto;
    min-height: 0;
    padding: 6px;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .ib-row {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 7px 9px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-side);
    color: var(--fg);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .ib-row:hover {
    background: var(--row-hover);
    border-color: var(--accent);
  }
  .ib-row.active {
    background: var(--row-active);
    border-color: var(--accent);
  }
  .ib-row-top {
    display: flex;
    align-items: center;
    gap: 5px;
    font-size: 0.74em;
  }
  .ib-row-route {
    display: flex;
    align-items: baseline;
    gap: 5px;
    font-size: 0.76em;
    font-family: var(--font-mono);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ib-from {
    font-weight: 600;
    color: var(--fg);
  }
  .ib-to {
    color: var(--fg-dim);
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .ib-row-subj {
    font-weight: 600;
    font-size: 0.86em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ib-row-snippet {
    font-size: 0.78em;
    color: var(--fg-dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ib-kind,
  .ib-chip {
    font-size: 0.72em;
    padding: 0 5px;
    border-radius: 4px;
    border: 1px solid var(--border);
    color: var(--fg-dim);
    text-transform: lowercase;
  }
  .ib-kind.kind-question,
  .ib-chip.warn {
    color: var(--warn);
    border-color: var(--warn);
  }
  .ib-kind.kind-alert {
    color: var(--danger);
    border-color: var(--danger);
  }
  .ib-kind.kind-answer,
  .ib-chip.done {
    color: var(--ok);
    border-color: var(--ok);
  }
  .ib-chip.new,
  .ib-kind.kind-task {
    color: var(--accent);
    border-color: var(--accent);
  }
  .ib-tick-row {
    display: flex;
    align-items: baseline;
    gap: 8px;
    padding: 5px 8px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg-side);
    font-size: 0.78em;
  }
  .ib-tick-detail {
    color: var(--fg-dim);
    word-break: break-word;
  }
  .ib-detail {
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow-y: auto;
    padding: 12px 14px;
    gap: 10px;
    background: var(--bg);
  }
  .ib-detail-head {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--border);
  }
  .ib-detail-badges {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  .ib-detail-subj {
    margin: 0;
    font-size: 1.08em;
    font-weight: 650;
  }
  .ib-detail-meta {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 0.82em;
  }
  .ib-detail-rcpts {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }
  .ib-rcpt-pill {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 6px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg-side);
  }
  .ib-detail-ids {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    font-size: 0.76em;
  }
  .ib-detail-body {
    margin: 0;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-side);
    font-family: var(--font-mono);
    font-size: 0.8em;
    line-height: 1.48;
    white-space: pre-wrap;
    word-break: break-word;
  }
  .ib-thread-tl {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding-top: 8px;
    border-top: 1px solid var(--border);
  }
  .ib-tl-item {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 7px 9px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-side);
    color: var(--fg);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .ib-tl-item.active {
    border-color: var(--accent);
    background: var(--row-active);
  }
  .ib-tl-head {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 0.76em;
  }
  .ib-tl-body {
    font-size: 0.78em;
    color: var(--fg-dim);
    white-space: pre-wrap;
    word-break: break-word;
  }
  @media (max-width: 820px) {
    .ib-main {
      grid-template-columns: minmax(0, 1fr);
    }
    .ib-list-pane {
      border-right: 0;
      border-bottom: 1px solid var(--border);
      max-height: 45vh;
    }
  }
</style>
