// Pure per-client weekly summary over a parsed event log. No IO and no clock: the caller passes the window.
// Rules: docs/design/event-history.md sections 9.3 (joins) and 9.4 (coverage, state time, episodes), LCC-05 branch.
import type { AgentStatus, ClientKeys, EventLogRead, Gap, LatticeEvent, WeeklyClientSummary } from "./types";

const DAY_MS = 86_400_000;

interface Span {
  from: number;
  to: number; // half-open [from, to), in epoch ms
}

interface Point<S> {
  t: number;
  state: S;
}

const iso = (ms: number) => new Date(ms).toISOString();

// Sort, then join overlapping or touching spans.
function merge(spans: Span[]): Span[] {
  const sorted = [...spans].sort((a, b) => a.from - b.from || a.to - b.to);
  const out: Span[] = [];
  for (const s of sorted) {
    if (s.to <= s.from) continue;
    const last = out[out.length - 1];
    if (last && s.from <= last.to) last.to = Math.max(last.to, s.to);
    else out.push({ ...s });
  }
  return out;
}

// Parts of a (merged) list that lie inside [w0, w1).
function clip(spans: Span[], w0: number, w1: number): Span[] {
  return merge(
    spans.map((s) => ({ from: Math.max(s.from, w0), to: Math.min(s.to, w1) })).filter((s) => s.to > s.from),
  );
}

// Parts of `a` not covered by `b`. Both merged and sorted.
function subtract(a: Span[], b: Span[]): Span[] {
  const out: Span[] = [];
  for (const s of a) {
    let cur = s.from;
    for (const t of b) {
      if (t.to <= cur) continue;
      if (t.from >= s.to) break;
      if (t.from > cur) out.push({ from: cur, to: t.from });
      cur = Math.max(cur, t.to);
    }
    if (cur < s.to) out.push({ from: cur, to: s.to });
  }
  return out;
}

const overlapMs = (spans: Span[], a: number, b: number) =>
  spans.reduce((sum, s) => sum + Math.max(0, Math.min(s.to, b) - Math.max(s.from, a)), 0);

const contains = (spans: Span[], t: number) => spans.some((s) => t >= s.from && t < s.to);

// Monday 00:00 UTC after t: the file boundary a capped collector waits for (5.2).
function nextWeekStart(t: number): number {
  const d = new Date(t);
  const sinceMonday = (d.getUTCDay() + 6) % 7;
  return Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate() - sinceMonday) + 7 * DAY_MS;
}

const runOf = (e: LatticeEvent): string | undefined => ("collector" in e ? e.collector : undefined);

// Collector coverage (9.4): a start or heartbeat at t covers to the earliest of the next collector line of its run,
// the next collector.start of any run, and t + 2 * every. Bridge read errors are then taken out (failing read to next ok).
function observedAndGaps(events: LatticeEvent[], w0: number, w1: number): { observed: Span[]; gaps: Gap[] } {
  const collectorAt = events.flatMap((e, i) => (e.kind.startsWith("collector.") ? [i] : []));
  const everyByRun = new Map<string, number>();
  for (const i of collectorAt) {
    const e = events[i];
    if (e.kind === "collector.start") everyByRun.set(e.collector, e.every);
  }

  const covered: Span[] = [];
  const capped: Span[] = [];
  for (const [k, i] of collectorAt.entries()) {
    const e = events[i];
    const t = Date.parse(e.ts);
    if (e.kind === "collector.capped") capped.push({ from: t, to: nextWeekStart(t) });
    if (e.kind !== "collector.start" && e.kind !== "collector.heartbeat") continue;
    const every = everyByRun.get(e.collector);
    if (every === undefined) continue; // a run with no start has no period to cover from
    let end = t + 2 * every * 1000;
    for (const j of collectorAt.slice(k + 1)) {
      const f = events[j];
      if (runOf(f) === e.collector) {
        end = Math.min(end, Date.parse(f.ts));
        break;
      }
    }
    for (const j of collectorAt.slice(k + 1)) {
      const f = events[j];
      if (f.kind === "collector.start") {
        end = Math.min(end, Date.parse(f.ts));
        break;
      }
    }
    covered.push({ from: t, to: end });
  }

  const bridgeErrors: Span[] = [];
  let failingSince: number | null = null;
  for (const e of events) {
    if (e.kind !== "bridge.read") continue;
    const t = Date.parse(e.ts);
    if (!e.ok && failingSince === null) failingSince = t;
    else if (e.ok && failingSince !== null) {
      bridgeErrors.push({ from: failingSince, to: t });
      failingSince = null;
    }
  }
  if (failingSince !== null) bridgeErrors.push({ from: failingSince, to: w1 });

  const coveredIn = clip(covered, w0, w1);
  const bridgeIn = clip(bridgeErrors, w0, w1);
  const observed = subtract(coveredIn, bridgeIn);
  const cappedIn = clip(capped, w0, w1);

  // Each unobserved piece takes one reason. Split at every edge first so a piece never changes reason inside itself.
  const edges = new Set<number>([w0, w1]);
  for (const s of [...coveredIn, ...bridgeIn, ...cappedIn]) {
    edges.add(s.from);
    edges.add(s.to);
  }
  const points = [...edges].filter((t) => t >= w0 && t <= w1).sort((a, b) => a - b);
  const gaps: Gap[] = [];
  for (let k = 0; k + 1 < points.length; k++) {
    const a = points[k];
    const b = points[k + 1];
    const mid = (a + b) / 2;
    if (contains(observed, mid)) continue;
    const reason = contains(cappedIn, mid) ? "capped" : contains(bridgeIn, mid) ? "bridge-error" : "collector-off";
    const last = gaps[gaps.length - 1];
    if (last && last.reason === reason && last.to === iso(a)) last.to = iso(b);
    else gaps.push({ from: iso(a), to: iso(b), reason });
  }
  return { observed, gaps };
}

// Points of one key, in order. The state at w0 is the last point before it (9.4); points at or after w1 are not used.
function durations<S>(points: Point<S>[], w0: number, w1: number, observed: Span[]): Map<S, number> {
  const out = new Map<S, number>();
  let cur: { state: S; from: number } | null = null;
  for (const p of points) {
    if (p.t < w0) {
      cur = { state: p.state, from: w0 };
      continue;
    }
    if (p.t >= w1) break;
    if (cur) out.set(cur.state, (out.get(cur.state) ?? 0) + overlapMs(observed, cur.from, p.t));
    cur = { state: p.state, from: p.t };
  }
  if (cur) out.set(cur.state, (out.get(cur.state) ?? 0) + overlapMs(observed, cur.from, w1));
  return out;
}

// Changes from one state to another inside the window. A change across a gap is still one change (9.4).
function changes<S>(points: Point<S>[], w0: number, w1: number, from: S, to: S): number {
  let cur: S | undefined;
  let n = 0;
  for (const p of points) {
    if (p.t < w0) {
      cur = p.state;
      continue;
    }
    if (p.t >= w1) break;
    if (cur === from && p.state === to) n++;
    cur = p.state;
  }
  return n;
}

/**
 * The per-client weekly summary. `events` must be the parsed log for the weeks that overlap the window (parseEventLog
 * sorts them). Joins follow 9.3: fleet, agent and brain events by client.fleet; ticket events by board; release and
 * deploy events by repo; collector and bridge events for every client.
 */
/**
 * Collector coverage alone (9.4): what `weeklyClientSummary(...).coverage` reports, without a client. Coverage applies to
 * every client the same way, so the fleet view shows it before any client is registered (LCC-19). Same rules, same code.
 */
export function weeklyCoverage(read: EventLogRead, window: { from: Date; to: Date }): WeeklyClientSummary["coverage"] {
  const w0 = window.from.getTime();
  const w1 = window.to.getTime();
  if (!(w1 > w0)) throw new RangeError("window.to must be after window.from");
  const { observed, gaps } = observedAndGaps(read.events, w0, w1);
  return { observedMs: observed.reduce((sum, s) => sum + (s.to - s.from), 0), totalMs: w1 - w0, gaps };
}

export function weeklyClientSummary(
  read: EventLogRead,
  client: ClientKeys,
  window: { from: Date; to: Date },
): WeeklyClientSummary {
  const w0 = window.from.getTime();
  const w1 = window.to.getTime();
  if (!(w1 > w0)) throw new RangeError("window.to must be after window.from");
  const totalMs = w1 - w0;
  const events = read.events;
  const inWindow = (e: LatticeEvent) => {
    const t = Date.parse(e.ts);
    return t >= w0 && t < w1;
  };

  const { observed, gaps } = observedAndGaps(events, w0, w1);
  const observedMs = observed.reduce((sum, s) => sum + (s.to - s.from), 0);

  // Fleet service: up and down, with unknown as the rest of the window.
  const svc: Point<boolean>[] = events.flatMap((e) =>
    e.kind === "fleet.service" && e.fleet === client.fleet ? [{ t: Date.parse(e.ts), state: e.active }] : [],
  );
  const svcMs = durations(svc, w0, w1, observed);
  const upMs = svcMs.get(true) ?? 0;
  const downMs = svcMs.get(false) ?? 0;
  const fleetService = {
    upMs,
    downMs,
    unknownMs: totalMs - upMs - downMs,
    wentDown: changes(svc, w0, w1, true, false),
  };

  // Brain: the brain the registry names for this client, joined on fleet and brain (9.3). A fleet whose events name
  // another brain has no events for this one, so the summary is null rather than someone else's status.
  const brainPts: Point<boolean>[] = events.flatMap((e) =>
    e.kind === "brain.reachable" && e.fleet === client.fleet && e.brain === client.brain
      ? [{ t: Date.parse(e.ts), state: e.reachable }]
      : [],
  );
  let brain: WeeklyClientSummary["brain"] = null;
  if (brainPts.length > 0) {
    const ms = durations(brainPts, w0, w1, observed);
    const reachableMs = ms.get(true) ?? 0;
    const unreachableMs = ms.get(false) ?? 0;
    brain = {
      name: client.brain,
      reachableMs,
      unreachableMs,
      unknownMs: totalMs - reachableMs - unreachableMs,
      lost: changes(brainPts, w0, w1, true, false),
    };
  }

  // Agents: a blocked episode runs from a change to blocked until the next status that is not blocked (9.4).
  const byAgent = new Map<string, Point<AgentStatus | null>[]>();
  for (const e of events) {
    if (e.kind !== "agent.state" || e.fleet !== client.fleet) continue;
    const list = byAgent.get(e.agent) ?? [];
    list.push({ t: Date.parse(e.ts), state: e.to });
    byAgent.set(e.agent, list);
  }
  const blocked: WeeklyClientSummary["agents"]["blocked"] = [];
  const blockedNow: string[] = [];
  let blockedEpisodes = 0;
  let blockedMs = 0;
  for (const agent of [...byAgent.keys()].sort()) {
    const pts = byAgent.get(agent) ?? [];
    let prev: AgentStatus | null | undefined;
    for (const p of pts) {
      if (p.t >= w0) break;
      prev = p.state;
    }
    let open: number | null = prev === "blocked" ? w0 : null;
    const spans: { start: number; end: number | null }[] = [];
    for (const p of pts) {
      if (p.t < w0 || p.t >= w1) continue;
      if (open === null && p.state === "blocked") open = p.t;
      else if (open !== null && p.state !== "blocked") {
        spans.push({ start: open, end: p.t });
        open = null;
      }
    }
    if (open !== null) {
      spans.push({ start: open, end: null });
      blockedNow.push(agent);
    }
    if (spans.length === 0) continue;
    const episodes = spans.map((s) => {
      const observedEp = overlapMs(observed, s.start, s.end ?? w1);
      blockedMs += observedEp;
      return { from: iso(s.start), to: s.end === null ? null : iso(s.end), observedMs: observedEp };
    });
    blockedEpisodes += episodes.length;
    blocked.push({ agent, episodes });
  }

  // Tickets: by board. Moves inside the window only, exact when the source is git (9.4).
  const items: WeeklyClientSummary["tickets"]["items"] = [];
  for (const e of events) {
    if (e.kind !== "ticket.status" || e.board !== client.board || !inWindow(e)) continue;
    items.push({
      board: e.board,
      ticket: e.ticket,
      from: e.from,
      to: e.to,
      ts: e.ts,
      src: e.src === "git" ? "git" : "board",
    });
  }
  const byTo: Record<string, number> = {};
  for (const it of items) if (it.to !== null) byTo[it.to] = (byTo[it.to] ?? 0) + 1;

  // Releases and deploys: by repo.
  const releaseEvents = events.flatMap((e) => (e.kind === "release.published" && e.repo === client.repo ? [e] : []));
  const releasesIn = releaseEvents
    .filter(inWindow)
    .map((e) => ({ repo: e.repo, tag: e.tag, ts: e.ts, prerelease: e.prerelease }));
  let last: WeeklyClientSummary["releases"]["last"] = null;
  for (const e of releaseEvents) {
    if (Date.parse(e.ts) >= w1) continue;
    if (last === null || Date.parse(e.ts) >= Date.parse(last.ts)) last = { repo: e.repo, tag: e.tag, ts: e.ts };
  }

  const deploys: WeeklyClientSummary["deploys"] = {
    staging: { success: 0, failure: 0 },
    production: { success: 0, failure: 0 },
  };
  for (const e of events) {
    if (e.kind !== "deploy.status" || e.repo !== client.repo || !inWindow(e)) continue;
    if (e.state === "success") deploys[e.env].success++;
    else if (e.state === "failure" || e.state === "error") deploys[e.env].failure++;
  }

  return {
    client: client.slug,
    fleet: client.fleet,
    window: { from: iso(w0), to: iso(w1) },
    coverage: { observedMs, totalMs, gaps },
    fleetService,
    brain,
    agents: { blocked, blockedEpisodes, blockedMs, blockedNow },
    tickets: {
      moved: new Set(items.map((i) => i.ticket)).size,
      transitions: items.length,
      toDone: items.filter((i) => i.to === "done").length,
      byTo,
      items,
    },
    releases: { inWindow: releasesIn, last },
    deploys,
  };
}
