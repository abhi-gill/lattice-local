import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { cancelBrainSearch, recallBrains, searchBrains } from "../../ipc/brain";
import type { BrainItem, BrainSearchEvent } from "../../ipc/brain-types";
import { installMockIpc } from "../../testing/mock-ipc";
import { brainMock, resetBrainMock, seedBrains } from "../../testing/mocks/brain";
import { createSearchSession, defaultDeps, mapBrainDone, type SessionDeps } from "./search-session";

beforeAll(() => installMockIpc());
beforeEach(() => {
  resetBrainMock();
  seedBrains([{ name: "Alpha", health: "connected" }, { name: "Beta", health: "connected" }, { name: "Gamma", health: "connected" }]);
});

const names = () => (id: string) => brainMock.brains.find((b) => b.id === id)?.name ?? id;
const ids = () => brainMock.brains.map((b) => b.id);
const until = async (f: () => boolean) => {
  for (let i = 0; i < 200 && !f(); i++) await new Promise((r) => setTimeout(r, 5));
  expect(f()).toBe(true);
};
const mk = (kind: "search" | "recall" = "search") => createSearchSession(kind, defaultDeps(kind, names()));

describe("SearchSession with the mock backend", () => {
  it("batches_merge_as_they_arrive_with_attribution", async () => {
    const s = mk();
    await s.run("cats", ids().slice(0, 2), 10);
    await until(() => !s.state.running);
    expect([...s.state.perBrain.values()].map((p) => p.status)).toEqual(["ok", "ok"]);
    // 2 brains x 3 rows, shared uri collapsed: 5 rows; the collapsed row lists both origins.
    expect(s.state.rows).toHaveLength(5);
    const shared = s.state.rows.find((r) => r.primary.id === "shared")!;
    expect(shared.origins.map((o) => o.brainName).sort()).toEqual(["Alpha", "Beta"]);
    expect(s.state.rows.every((r) => r.origins.every((o) => o.brainName !== ""))).toBe(true);
  });

  it("partial_failure_keeps_other_rows", async () => {
    const [a, b] = ids();
    brainMock.behavior[b] = "error";
    const s = mk();
    await s.run("q", [a, b], 10);
    await until(() => !s.state.running);
    expect(s.state.perBrain.get(b)).toMatchObject({ status: "error", error: "offline" });
    expect(s.state.perBrain.get(a)?.status).toBe("ok");
    expect(s.state.rows.length).toBe(3);
    expect(s.state.rows.every((r) => r.primary.brainId === a)).toBe(true);
  });

  it("offline_stale_brain_is_marked_stale", async () => {
    const [a] = ids();
    brainMock.behavior[a] = "offline-stale";
    const s = mk();
    await s.run("q", [a], 10);
    await until(() => !s.state.running);
    expect(s.state.perBrain.get(a)?.status).toBe("stale");
    expect(s.state.rows.every((r) => r.stale)).toBe(true);
  });

  it("cancel_mid_stream_marks_pending_cancelled", async () => {
    const [a, b] = ids();
    brainMock.behavior[b] = "slow";
    const s = mk();
    await s.run("q", [a, b], 10);
    await until(() => s.state.perBrain.get(a)?.status === "ok");
    expect(s.state.running).toBe(true);
    s.cancel();
    expect(s.state.running).toBe(false);
    expect(s.state.perBrain.get(b)?.status).toBe("cancelled");
    expect(s.state.perBrain.get(a)?.status).toBe("ok");
    await until(() => brainMock.calls.some((c) => c.name === "brain_search_cancel"));
  });

  it("recall_session_uses_fact_rows", async () => {
    const s = mk("recall");
    await s.run("q", [ids()[0]], 10);
    await until(() => !s.state.running);
    expect(s.state.rows.map((r) => r.primary.kind)).toEqual(["fact", "fact"]);
    expect(brainMock.calls.some((c) => c.name === "brain_recall")).toBe(true);
  });

  it("unknown_brain_is_refused_before_any_event", async () => {
    const s = mk();
    await s.run("q", ["nope"], 10);
    expect(s.state.running).toBe(false);
    expect(s.state.error).toBeTruthy();
    expect(s.state.rows).toEqual([]);
  });

  it("new_run_cancels_previous", async () => {
    const [a, b] = ids();
    brainMock.behavior[a] = "slow";
    const s = mk();
    await s.run("first", [a], 10);
    await until(() => s.state.searchId !== null);
    const firstId = s.state.searchId;
    await s.run("second", [b], 10);
    await until(() => !s.state.running);
    expect(brainMock.calls.some((c) => c.name === "brain_search_cancel" && c.args.searchId === firstId)).toBe(true);
    expect(s.state.query).toBe("second");
    expect(s.state.perBrain.has(a)).toBe(false);
    expect(s.state.rows.every((r) => r.primary.brainId === b)).toBe(true);
  });

  it("searched_ids_are_exactly_the_passed_ids", async () => {
    const [a] = ids();
    const s = mk();
    await s.run("q", [a, a], 10);
    await until(() => !s.state.running);
    const call = brainMock.calls.find((c) => c.name === "brain_search")!;
    expect(call.args.brainIds).toEqual([a]);
  });
});

describe("SearchSession event reducer (scripted deps)", () => {
  const item = (brainId: string, id: string, rank: number): BrainItem => ({
    brainId,
    brainName: brainId,
    id,
    title: id,
    snippet: id,
    uri: null,
    score: null,
    rank,
    kind: "search",
    stale: false,
    degraded: false,
  });

  function scripted() {
    const handlers: Array<(e: BrainSearchEvent) => void> = [];
    const cancel = vi.fn(async () => undefined);
    const deps: SessionDeps = {
      search: async (_i, _q, _l, on) => {
        handlers.push(on);
        return 7;
      },
      cancel,
      nameOf: (id) => id.toUpperCase(),
    };
    return { deps, send: (e: BrainSearchEvent, run = handlers.length - 1) => handlers[run](e), cancel };
  }

  it("stale_run_events_ignored", async () => {
    const t = scripted();
    const s = createSearchSession("search", t.deps);
    await s.run("q", ["a"], 5);
    t.send({ kind: "start", id: "7", brainId: "a" });
    // A different stream id on the same channel is not ours.
    t.send({ kind: "batch", id: "99", brainId: "a", items: [item("a", "x", 1)] });
    expect(s.state.rows).toEqual([]);
    // A second run supersedes the first; late events of the first run are dropped.
    await s.run("q2", ["a"], 5);
    t.send({ kind: "batch", id: "7", brainId: "a", items: [item("a", "old", 1)] }, 0);
    expect(s.state.perBrain.get("a")?.status).toBe("pending");
    t.send({ kind: "start", id: "8", brainId: "a" });
    t.send({ kind: "batch", id: "8", brainId: "a", items: [item("a", "y", 1)] });
    expect(s.state.rows.map((r) => r.primary.id)).toEqual(["y"]);
  });

  it("events_before_start_are_ignored_and_done_stops_running", async () => {
    const t = scripted();
    const s = createSearchSession("search", t.deps);
    await s.run("q", ["a"], 5);
    t.send({ kind: "batch", id: "7", brainId: "a", items: [item("a", "x", 1)] });
    expect(s.state.rows).toEqual([]);
    t.send({ kind: "start", id: "7", brainId: "a" });
    t.send({ kind: "done", id: "7" });
    expect(s.state.running).toBe(false);
  });

  it("cancel_before_id_known_sends_cancel_when_command_returns", async () => {
    let resolve: (n: number) => void = () => undefined;
    const cancel = vi.fn(async () => undefined);
    const s = createSearchSession("search", { search: () => new Promise<number>((r) => (resolve = r)), cancel, nameOf: (i) => i });
    const p = s.run("q", ["a"], 5);
    s.cancel();
    expect(cancel).not.toHaveBeenCalled();
    resolve(41);
    await p;
    expect(cancel).toHaveBeenCalledWith(41);
    expect(s.state.running).toBe(false);
  });

  it("brain_done_mapping_table", () => {
    const e = (over: Partial<Extract<BrainSearchEvent, { kind: "brainDone" }>>) =>
      ({ kind: "brainDone", id: "1", brainId: "a", ok: true, stale: false, degraded: false, error: null, ...over }) as Extract<BrainSearchEvent, { kind: "brainDone" }>;
    expect(mapBrainDone(e({}))).toEqual({ status: "ok" });
    expect(mapBrainDone(e({ stale: true }))).toEqual({ status: "stale" });
    expect(mapBrainDone(e({ degraded: true }))).toEqual({ status: "degraded" });
    expect(mapBrainDone(e({ ok: false, error: "[brain/cancelled]" }))).toEqual({ status: "cancelled" });
    expect(mapBrainDone(e({ ok: false, error: "[brain/auth_required]" }))).toEqual({ status: "error", error: "auth required" });
    expect(mapBrainDone(e({ ok: false, error: "[brain/timeout]" }))).toEqual({ status: "error", error: "failed" });
    expect(mapBrainDone(e({ ok: false, error: null }))).toEqual({ status: "error", error: "failed" });
  });

  it("ipc wrappers are the default deps", () => {
    const d = defaultDeps("recall", (i) => i);
    expect(d.search).toBe(recallBrains);
    expect(d.cancel).toBe(cancelBrainSearch);
    expect(defaultDeps("search", (i) => i).search).toBe(searchBrains);
  });
});
