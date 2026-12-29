import { beforeAll, describe, expect, it } from "vitest";
import { installMockIpc } from "../testing/mock-ipc";
import { memoryVault } from "../testing/mocks/vault-basic";
import "../testing/mocks/search";
import { cancelSearch, startSearch } from "./search";
import type { SearchEvent } from "./types";

beforeAll(() => installMockIpc());

function collect(): { events: SearchEvent[]; onEvent: (e: SearchEvent) => void; done: Promise<SearchEvent> } {
  const events: SearchEvent[] = [];
  let resolve!: (e: SearchEvent) => void;
  const done = new Promise<SearchEvent>((r) => (resolve = r));
  return {
    events,
    onEvent: (e) => {
      events.push(e);
      if (e.kind === "done") resolve(e);
    },
    done,
  };
}

const base = { matchCase: false, regex: false };

describe("startSearch / cancelSearch (Channel wrappers)", () => {
  it("creates a channel, returns the id and streams batch then done", async () => {
    memoryVault.seed("one/a.md", "Hello alphaneedle");
    memoryVault.seed("one/b.md", "none");
    const c = collect();
    const id = await startSearch("alphaneedle", base, c.onEvent);
    expect(typeof id).toBe("number");
    const done = await c.done;
    expect(done).toMatchObject({ kind: "done", id, files: 1, matches: 1, truncated: false });
    const batch = c.events[0];
    expect(batch.kind).toBe("batch");
    if (batch.kind === "batch") expect(batch.results[0]).toMatchObject({ path: "one/a.md", matches: [{ line: 1, col: 6, len: 11 }] });
  });

  it("a new search cancels the previous one", async () => {
    for (let i = 0; i < 200; i++) memoryVault.seed(`two/n${i}.md`, "betaneedle");
    const first = collect();
    const id1 = await startSearch("betaneedle", base, first.onEvent);
    const second = collect();
    const id2 = await startSearch("betaneedle", base, second.onEvent);
    expect(id2).toBeGreaterThan(id1);
    expect(await first.done).toMatchObject({ id: id1, cancelled: true });
    expect(await second.done).toMatchObject({ id: id2, cancelled: false, files: 200 });
  });

  it("cancelSearch stops the active search; unknown ids are ignored", async () => {
    for (let i = 0; i < 200; i++) memoryVault.seed(`three/n${i}.md`, "gammaneedle");
    const c = collect();
    const id = await startSearch("gammaneedle", base, c.onEvent);
    await cancelSearch(id + 50);
    await cancelSearch(id);
    expect(await c.done).toMatchObject({ id, cancelled: true });
  });
});
