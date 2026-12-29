import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Bookmarks, type BookmarkStore } from "./Bookmarks";
import { Events } from "./events";

function fakeStore(initial = '{"items":[]}') {
  let text = initial;
  const saves: string[] = [];
  let release: (() => void) | null = null;
  let hold = false;
  let active = 0;
  let maxActive = 0;
  const store: BookmarkStore = {
    load: vi.fn(async () => text),
    save: vi.fn(async (json: string) => {
      active++;
      maxActive = Math.max(maxActive, active);
      if (hold) await new Promise<void>((r) => (release = r));
      text = json;
      saves.push(json);
      active--;
    }),
  };
  return {
    store,
    saves,
    get text() {
      return text;
    },
    hold(v: boolean) {
      hold = v;
    },
    release: () => release?.(),
    maxActive: () => maxActive,
  };
}

async function make(initial?: string) {
  const f = fakeStore(initial);
  const b = new Bookmarks(f.store);
  await b.ensureLoaded();
  return { f, b };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

const UNKNOWN =
  '{"items":[{"type":"file","path":"a/b.md","title":"B","ctime":123,"x":{"y":[1,2]}},{"type":"group","title":"G","collapsed":true,"items":[{"type":"file","path":"c.md","zz":null}],"meta":"m"}],"version":2}';

describe("Bookmarks model", () => {
  it("loads an empty default", async () => {
    const { b } = await make();
    expect(b.list()).toEqual([]);
    expect(b.isLoaded()).toBe(true);
  });

  it("an unmodified load serializes to identical canonical JSON (unknown fields and key order kept)", async () => {
    const { b } = await make(UNKNOWN);
    expect(b.serialize()).toBe(JSON.stringify(JSON.parse(UNKNOWN)));
    expect(b.list()).toHaveLength(2);
  });

  it("add/remove/toggle/isBookmarked", async () => {
    const { b } = await make();
    expect(b.add("n.md")).not.toBeNull();
    expect(b.isBookmarked("n.md")).toBe(true);
    expect(b.add("n.md")).toBeNull(); // no duplicates
    expect(b.toggle("n.md")).toBe(false);
    expect(b.isBookmarked("n.md")).toBe(false);
    expect(b.toggle("n.md")).toBe(true);
    expect(b.remove("n.md")).toBe(true);
    expect(b.remove("n.md")).toBe(false);
  });

  it("groups: add, rename, move in and out, remove", async () => {
    const { b } = await make();
    const g = b.addGroup("Work")!;
    const f = b.add("n.md", { title: "N" })!;
    expect(b.moveItem(f.id, g.id)).toBe(true);
    expect(b.list()).toHaveLength(1);
    expect(g.items).toHaveLength(1);
    expect(b.isBookmarked("n.md")).toBe(true);
    expect(b.renameItem(g.id, "Projects")).toBe(true);
    expect(g.title).toBe("Projects");
    expect(b.moveItem(f.id, null)).toBe(true);
    expect(b.list()).toHaveLength(2);
    expect(b.removeItem(g.id)).toBe(true);
    expect(b.list()).toHaveLength(1);
  });

  it("refuses to move a group into itself or its descendants", async () => {
    const { b } = await make();
    const a = b.addGroup("A")!;
    const c = b.addGroup("C", a.id)!;
    expect(b.moveItem(a.id, a.id)).toBe(false);
    expect(b.moveItem(a.id, c.id)).toBe(false);
  });

  it("limits group nesting depth", async () => {
    const { b } = await make();
    let parent: string | null = null;
    let made = 0;
    for (let i = 0; i < 12; i++) {
      const g: ReturnType<Bookmarks["addGroup"]> = b.addGroup(`g${i}`, parent);
      if (!g) break;
      made++;
      parent = g.id;
    }
    expect(made).toBe(7);
  });

  it("vault rename updates matching items (files and folder prefixes); delete removes them", async () => {
    const { b } = await make('{"items":[{"type":"file","path":"a.md"},{"type":"file","path":"dir/x.md"},{"type":"group","title":"G","items":[{"type":"file","path":"dir/y.md"}]}]}');
    const vault = new Events();
    b.attach(vault);
    vault.trigger("rename", { path: "b.md" }, "a.md");
    expect(b.isBookmarked("b.md")).toBe(true);
    expect(b.isBookmarked("a.md")).toBe(false);
    vault.trigger("rename", { path: "dir2" }, "dir");
    expect(b.isBookmarked("dir2/x.md")).toBe(true);
    expect(b.isBookmarked("dir2/y.md")).toBe(true);
    vault.trigger("delete", { path: "dir2/x.md" });
    expect(b.isBookmarked("dir2/x.md")).toBe(false);
    vault.trigger("delete", { path: "dir2" });
    expect(b.isBookmarked("dir2/y.md")).toBe(false);
    b.detach();
    vault.trigger("delete", { path: "b.md" });
    expect(b.isBookmarked("b.md")).toBe(true);
  });

  it("saves are debounced 300 ms into a single write", async () => {
    const { f, b } = await make();
    b.add("a.md");
    b.add("b.md");
    await vi.advanceTimersByTimeAsync(299);
    expect(f.store.save).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(2);
    expect(f.store.save).toHaveBeenCalledTimes(1);
    expect(JSON.parse(f.text).items.map((i: { path: string }) => i.path)).toEqual(["a.md", "b.md"]);
  });

  it("saves are serialized: a change during a slow save waits for it", async () => {
    const { f, b } = await make();
    f.hold(true);
    b.add("a.md");
    await vi.advanceTimersByTimeAsync(301);
    expect(f.store.save).toHaveBeenCalledTimes(1);
    b.add("b.md");
    await vi.advanceTimersByTimeAsync(301);
    expect(f.store.save).toHaveBeenCalledTimes(1); // still waiting on the first
    f.hold(false);
    f.release();
    await vi.advanceTimersByTimeAsync(400);
    expect(f.store.save).toHaveBeenCalledTimes(2);
    expect(f.maxActive()).toBe(1);
    expect(JSON.parse(f.text).items).toHaveLength(2);
  });

  it("does not save during load or for a plain load", async () => {
    const f = fakeStore(UNKNOWN);
    const b = new Bookmarks(f.store);
    await b.ensureLoaded();
    await vi.advanceTimersByTimeAsync(1000);
    expect(f.store.save).not.toHaveBeenCalled();
  });

  it("ignores mutations before load completes", () => {
    const f = fakeStore();
    const b = new Bookmarks(f.store);
    expect(b.add("a.md")).toBeNull();
    expect(b.addGroup("g")).toBeNull();
  });

  it("saved JSON keeps unknown fields and the order of untouched items", async () => {
    const { f, b } = await make(UNKNOWN);
    b.add("new.md");
    await b.flush();
    const saved = JSON.parse(f.text);
    expect(saved.version).toBe(2);
    expect(saved.items[0]).toEqual({ type: "file", path: "a/b.md", title: "B", ctime: 123, x: { y: [1, 2] } });
    expect(Object.keys(saved.items[0])).toEqual(["type", "path", "title", "ctime", "x"]);
    expect(saved.items[1].collapsed).toBe(true);
    expect(saved.items[1].items[0].zz).toBeNull();
    expect(saved.items[2]).toEqual({ type: "file", path: "new.md" });
  });

  it("flush writes a pending change immediately; failed saves are retried on the next flush", async () => {
    const { f, b } = await make();
    b.add("a.md");
    await b.flush();
    expect(f.store.save).toHaveBeenCalledTimes(1);
    (f.store.save as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error("x"));
    b.add("b.md");
    await b.flush();
    await b.flush();
    expect(JSON.parse(f.text).items).toHaveLength(2);
  });

  it("reload flushes then reads the store again", async () => {
    const { f, b } = await make();
    b.add("a.md");
    await b.reload();
    expect(f.saves).toHaveLength(1);
    expect(b.isBookmarked("a.md")).toBe(true);
  });

  it("tolerates malformed stored data", async () => {
    const { b } = await make("not json");
    expect(b.list()).toEqual([]);
    expect(b.add("a.md")).not.toBeNull();
  });
});
