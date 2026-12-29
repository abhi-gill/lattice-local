// @vitest-environment node
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { Events } from "../model/events";
import { AgentStore, getAgentStore, type AgentSource } from "./store.svelte";

const SENTINEL = "SENTINEL-SECRET-TEXT";

class FakeVault extends Events {
  files: Record<string, string> = { "a.md": "one" };
  rawReads = 0;
  failNext = false;
  cachedRead = () => {
    throw new Error("cachedRead must never be used");
  };
  async rawRead(path: string) {
    this.rawReads++;
    if (this.failNext) throw new Error(`boom ${path} ${SENTINEL}`);
    if (!(path in this.files)) throw new Error("missing");
    return { text: this.files[path], sha256: "x" };
  }
  getFiles() {
    return Object.keys(this.files).map((path) => ({ path }));
  }
}

const mk = (v: FakeVault) => new AgentStore(v as never, 150);
const textSource = (interested: (p: string) => boolean = (p) => p === "a.md"): AgentSource<string> & { loads: number } => {
  const s = {
    id: "t",
    loads: 0,
    interested,
    async load(io: { read(p: string): Promise<string | null> }) {
      s.loads++;
      const t = await io.read("a.md");
      if (t === null) throw new Error("gone");
      if (t.startsWith("{")) JSON.parse(t);
      return t;
    },
  };
  return s;
};
const flush = async () => {
  await vi.advanceTimersByTimeAsync(200);
};

let spies: ReturnType<typeof vi.spyOn>[] = [];
beforeEach(() => {
  vi.useFakeTimers();
  spies = (["log", "warn", "error", "info", "debug"] as const).map((m) => vi.spyOn(console, m).mockImplementation(() => {}));
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("AgentStore", () => {
  it("re-reads fresh text via rawRead after a modify (stale trap)", async () => {
    const v = new FakeVault();
    const st = mk(v);
    const src = textSource();
    st.attach(src);
    st.start();
    await flush();
    expect(st.get("t")?.data).toBe("one");
    v.files["a.md"] = "two";
    v.trigger("modify", { path: "a.md" });
    await flush();
    expect(st.get("t")?.data).toBe("two");
    expect(v.rawReads).toBeGreaterThanOrEqual(2);
  });

  it("ignores uninterested paths and collapses bursts", async () => {
    const v = new FakeVault();
    const st = mk(v);
    const src = textSource();
    st.attach(src);
    st.start();
    await flush();
    const base = src.loads;
    v.trigger("modify", { path: "other.md" });
    await flush();
    expect(src.loads).toBe(base);
    v.trigger("modify", { path: "a.md" });
    v.trigger("modify", { path: "a.md" });
    v.trigger("create", { path: "a.md" });
    await flush();
    expect(src.loads).toBe(base + 1);
  });

  it("keeps last good data on throw or bad JSON, generic error, then retries", async () => {
    const v = new FakeVault();
    const st = mk(v);
    st.attach(textSource());
    st.start();
    await flush();
    v.failNext = true;
    v.trigger("modify", { path: "a.md" });
    await flush();
    expect(st.get("t")?.data).toBe("one");
    expect(st.get("t")?.error).toBe("could not read agent files");
    v.failNext = false;
    v.files["a.md"] = `{"partial": ${SENTINEL}`;
    v.trigger("modify", { path: "a.md" });
    await flush();
    expect(st.get("t")?.data).toBe("one");
    expect(st.get("t")?.error).toBe("could not read agent files");
    v.files["a.md"] = "three";
    v.trigger("modify", { path: "a.md" });
    await flush();
    expect(st.get("t")?.data).toBe("three");
    expect(st.get("t")?.error).toBeUndefined();
  });

  it("rename considers old and new path; delete refreshes", async () => {
    const v = new FakeVault();
    const st = mk(v);
    const src = textSource((p) => p === "a.md");
    st.attach(src);
    st.start();
    await flush();
    const base = src.loads;
    v.trigger("rename", { path: "b.md" }, "a.md");
    await flush();
    expect(src.loads).toBe(base + 1);
    v.trigger("delete", { path: "a.md" });
    await flush();
    expect(src.loads).toBe(base + 2);
  });

  it("goes loading -> ready, start is idempotent, one store per vault", async () => {
    const v = new FakeVault();
    const st = mk(v);
    st.attach(textSource());
    expect(st.get("t")?.status).toBe("loading");
    st.start();
    st.start();
    await flush();
    expect(st.get("t")?.status).toBe("ready");
    const src = textSource();
    const st2 = mk(v);
    st2.attach(src);
    st2.start();
    st2.start();
    await flush();
    expect(src.loads).toBe(1);
    const svc = { vault: v } as never;
    expect(getAgentStore(svc)).toBe(getAgentStore(svc));
  });

  it("never logs content", async () => {
    const v = new FakeVault();
    v.files["a.md"] = SENTINEL;
    const st = mk(v);
    st.attach(textSource());
    st.start();
    await flush();
    v.failNext = true;
    v.trigger("modify", { path: "a.md" });
    await flush();
    for (const s of spies) expect(s).not.toHaveBeenCalled();
  });
});
