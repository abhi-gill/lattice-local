// @vitest-environment node
import { describe, it, expect } from "vitest";
import { Transaction, type EditorState, type TransactionSpec } from "@codemirror/state";
import { openBuffer, serialize } from "./buffer";
import { SaveController, type SaveDeps, type SaveState } from "./save";
import type { NoteRead } from "../ipc/types";
import { noteFromBytes } from "../testing/note-from-bytes";

const enc = (s: string) => new TextEncoder().encode(s);
const STALE = "file changed on disk since it was read";

function setup(initial: string, path = "a.md") {
  const note: NoteRead = noteFromBytes(enc(initial));
  const { state, meta } = openBuffer(path, note);
  const h = {
    state: state as EditorState,
    disk: note,
    writes: [] as { text: string; base: string }[],
    creates: [] as { path: string; text: string }[],
    txs: [] as Transaction[],
    timers: [] as { fn: () => void; ms: number; live: boolean }[],
    writeImpl: null as null | ((text: string, base: string) => Promise<{ sha256: string; wrote: boolean }>),
    ctl: null as unknown as SaveController,
    states: [] as SaveState[],
    meta,
    edit(from: number, insert: string) {
      h.state = h.state.update({ changes: { from, insert } }).state;
      h.ctl.notifyDocChanged();
    },
    fire() {
      const t = h.timers.filter((x) => x.live).pop();
      if (!t) throw new Error("no live timer");
      t.live = false;
      t.fn();
    },
    live: () => h.timers.filter((x) => x.live).length,
  };
  let n = 0;
  const deps: SaveDeps = {
    write: (_p, text, base) => {
      h.writes.push({ text, base });
      if (h.writeImpl) return h.writeImpl(text, base);
      const sha = `sha${++n}`;
      h.disk = { ...h.disk, text, sha256: sha };
      return Promise.resolve({ sha256: sha, wrote: true });
    },
    read: () => Promise.resolve(h.disk),
    create: (p, text) => {
      h.creates.push({ path: p, text });
      return Promise.resolve({ sha256: "copy" });
    },
    setTimer: (fn, ms) => {
      const t = { fn, ms, live: true };
      h.timers.push(t);
      return t;
    },
    clearTimer: (t) => {
      (t as { live: boolean }).live = false;
    },
  };
  h.ctl = new SaveController({
    getState: () => h.state,
    dispatch: (spec: TransactionSpec) => {
      const tr = h.state.update(spec);
      h.txs.push(tr);
      h.state = tr.state;
      if (tr.docChanged) h.ctl.notifyDocChanged();
    },
    meta,
    deps,
  });
  h.ctl.onChange((s) => h.states.push(s));
  return h;
}

const flushMicro = () => new Promise((r) => setTimeout(r, 0));

describe("SaveController", () => {
  it("open never writes", async () => {
    const h = setup("hello\n");
    // tab-switch simulation: flush, external-change with same sha, reload with same text
    await h.ctl.flush();
    await h.ctl.onExternalChange();
    await h.ctl.reloadFromDisk();
    await h.ctl.flush();
    expect(h.writes.length).toBe(0);
    expect(h.ctl.state).toBe("clean");
  });

  it("starts readonly for mixed eol and never schedules or writes", async () => {
    const h = setup("a\r\nb\nc");
    expect(h.ctl.state).toBe("readonly");
    h.ctl.notifyDocChanged();
    await h.ctl.flush();
    expect(h.writes.length).toBe(0);
    expect(h.live()).toBe(0);
  });

  it("edit debounces 2000ms then one write with base=lastSha", async () => {
    const h = setup("hello\n");
    const base = h.meta.lastSha;
    h.edit(0, "X");
    expect(h.ctl.state).toBe("dirty");
    h.edit(1, "Y");
    expect(h.live()).toBe(1);
    expect(h.timers.at(-1)!.ms).toBe(2000);
    h.fire();
    await flushMicro();
    expect(h.writes).toEqual([{ text: "XYhello\n", base }]);
    expect(h.ctl.state).toBe("clean");
    expect(h.meta.lastSha).toBe("sha1");
    expect(h.meta.savedText).toBe("XYhello\n");
  });

  it("reverting an edit returns to clean without writing", () => {
    const h = setup("hello\n");
    h.edit(0, "X");
    h.state = h.state.update({ changes: { from: 0, to: 1, insert: "" } }).state;
    h.ctl.notifyDocChanged();
    expect(h.ctl.state).toBe("clean");
    expect(h.live()).toBe(0);
    expect(h.writes.length).toBe(0);
  });

  it("wrote:false returns to clean", async () => {
    const h = setup("a");
    h.writeImpl = () => Promise.resolve({ sha256: "same", wrote: false });
    h.edit(0, "b");
    h.fire();
    await flushMicro();
    expect(h.ctl.state).toBe("clean");
  });

  it("edit during in-flight save stays dirty and schedules another save", async () => {
    const h = setup("a");
    let resolve!: (v: { sha256: string; wrote: boolean }) => void;
    h.writeImpl = () => new Promise((r) => (resolve = r));
    h.edit(0, "b");
    h.fire();
    expect(h.ctl.state).toBe("saving");
    h.edit(0, "c");
    resolve({ sha256: "s1", wrote: true });
    await flushMicro();
    expect(h.ctl.state).toBe("dirty");
    expect(h.live()).toBe(1);
    h.writeImpl = null;
    h.fire();
    await flushMicro();
    expect(h.writes.length).toBe(2);
    expect(h.writes[1]).toEqual({ text: "cba", base: "s1" });
    expect(h.ctl.state).toBe("clean");
  });

  it("stale-sha rejection -> conflict, no retry, no overwrite", async () => {
    const h = setup("a");
    h.writeImpl = () => Promise.reject(STALE);
    h.edit(0, "b");
    h.fire();
    await flushMicro();
    expect(h.ctl.state).toBe("conflict");
    h.edit(0, "c");
    await h.ctl.flush();
    expect(h.writes.length).toBe(1);
    expect(h.live()).toBe(0);
    expect(h.ctl.state).toBe("conflict");
  });

  it("other rejection -> error with message only", async () => {
    const h = setup("secret note");
    h.writeImpl = () => Promise.reject(new Error("disk full"));
    h.edit(0, "b");
    h.fire();
    await flushMicro();
    expect(h.ctl.state).toBe("error");
    expect(h.ctl.error).toBe("disk full");
    expect(h.ctl.error).not.toContain("secret");
  });

  it("flush saves immediately and returns a promise", async () => {
    const h = setup("a");
    h.edit(0, "b");
    await h.ctl.flush();
    expect(h.writes.length).toBe(1);
    expect(h.live()).toBe(0);
    expect(h.ctl.state).toBe("clean");
  });

  it("CRLF + BOM text is written verbatim", async () => {
    const h = setup("﻿a\r\nb\r\n");
    h.edit(0, "X");
    await h.ctl.flush();
    expect(h.writes[0].text).toBe("﻿Xa\r\nb\r\n");
  });

  it("external change on clean buffer: one non-history transaction, no write", async () => {
    const h = setup("hello\n");
    h.disk = { ...h.disk, text: "hello world\n", sha256: "ext" };
    await h.ctl.onExternalChange();
    expect(h.txs.length).toBe(1);
    expect(h.txs[0].annotation(Transaction.addToHistory)).toBe(false);
    expect(h.txs[0].annotation(Transaction.userEvent)).toBe("external");
    expect(h.state.sliceDoc()).toBe("hello world\n");
    expect(h.meta.lastSha).toBe("ext");
    expect(h.meta.savedText).toBe("hello world\n");
    expect(h.writes.length).toBe(0);
    expect(h.ctl.state).toBe("clean");
    expect(h.live()).toBe(0);
  });

  it("external change on dirty buffer -> conflict", async () => {
    const h = setup("hello\n");
    h.edit(0, "X");
    h.disk = { ...h.disk, text: "other\n", sha256: "ext" };
    await h.ctl.onExternalChange();
    expect(h.ctl.state).toBe("conflict");
    expect(h.writes.length).toBe(0);
    expect(h.state.sliceDoc()).toBe("Xhello\n");
  });

  it("reloadFromDisk resolves a conflict by discarding local edits", async () => {
    const h = setup("hello\n");
    h.edit(0, "X");
    h.disk = { ...h.disk, text: "other\n", sha256: "ext" };
    await h.ctl.onExternalChange();
    await h.ctl.reloadFromDisk();
    expect(h.state.sliceDoc()).toBe("other\n");
    expect(h.ctl.state).toBe("clean");
    expect(h.writes.length).toBe(0);
  });

  it("keepMine re-reads sha then writes local text", async () => {
    const h = setup("hello\n");
    h.edit(0, "X");
    h.disk = { ...h.disk, text: "other\n", sha256: "ext" };
    await h.ctl.onExternalChange();
    await h.ctl.keepMine();
    expect(h.writes).toEqual([{ text: "Xhello\n", base: "ext" }]);
    expect(h.ctl.state).toBe("clean");
  });

  it("saveAsCopy creates a new file and leaves the buffer in conflict", async () => {
    const h = setup("hello\n");
    h.edit(0, "X");
    h.disk = { ...h.disk, text: "other\n", sha256: "ext" };
    await h.ctl.onExternalChange();
    await h.ctl.saveAsCopy("a (copy).md");
    expect(h.creates).toEqual([{ path: "a (copy).md", text: serialize(h.state, h.meta) }]);
    expect(h.creates[0].text).toBe("Xhello\n");
    expect(h.ctl.state).toBe("conflict");
  });

  it("onChange fires on transitions only", async () => {
    const h = setup("a");
    h.edit(0, "b");
    h.edit(0, "c");
    h.fire();
    await flushMicro();
    expect(h.states).toEqual(["dirty", "saving", "clean"]);
  });
});
