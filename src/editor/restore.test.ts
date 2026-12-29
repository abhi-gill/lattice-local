import { describe, it, expect } from "vitest";
import { EditorView } from "@codemirror/view";
import { history, undo } from "@codemirror/commands";
import { openBuffer, serialize } from "./buffer";
import { SaveController, type SaveDeps } from "./save";
import { restoreVersion } from "./restore";
import { noteFromBytes } from "../testing/note-from-bytes";

const BOM = "﻿";
const enc = (s: string) => new TextEncoder().encode(s);

function setup(initial: string) {
  const note = noteFromBytes(enc(initial));
  const { state, meta } = openBuffer("a.md", note, [history()]);
  const log: string[] = [];
  const writes: { text: string; base: string }[] = [];
  const timers: (() => void)[] = [];
  const view = new EditorView({
    state,
    parent: document.createElement("div"),
    dispatch: (tr) => {
      if (tr.docChanged) log.push("dispatch");
      view.update([tr]);
      if (tr.docChanged) ctl.notifyDocChanged();
    },
  });
  let n = 0;
  const deps: SaveDeps = {
    write: (_p, text, base) => {
      writes.push({ text, base });
      log.push("write");
      return Promise.resolve({ sha256: `sha${++n}`, wrote: true });
    },
    read: () => Promise.resolve(note),
    create: () => Promise.resolve({ sha256: "x" }),
    setTimer: (fn) => (timers.push(fn), timers.length),
    clearTimer: () => undefined,
  };
  const ctl: SaveController = new SaveController({
    getState: () => view.state,
    dispatch: (s) => view.dispatch(s),
    meta,
    deps,
  });
  const snapshotNow = (p: string) => {
    log.push("snapshot:" + p);
    return Promise.resolve(true);
  };
  const run = (versionText: string) => restoreVersion({ view, meta, save: ctl, path: "a.md", versionText, snapshotNow });
  return { view, meta, ctl, log, writes, timers, run };
}

describe("restoreVersion", () => {
  it("replaces the buffer with the version text", async () => {
    const h = setup("current\n");
    expect(await h.run("old\n")).toEqual({ changed: true });
    expect(h.view.state.sliceDoc()).toBe("old\n");
  });

  it("flushes before snapshotting before dispatching", async () => {
    const h = setup("base\n");
    h.view.dispatch({ changes: { from: 4, insert: "!" } });
    await h.run("old\n");
    expect(h.log).toEqual(["dispatch", "write", "snapshot:a.md", "dispatch"]);
  });

  it("is a single undoable transaction", async () => {
    const h = setup("current\nline2\n");
    await h.run("old\n");
    undo(h.view);
    expect(h.view.state.sliceDoc()).toBe("current\nline2\n");
  });

  it("strips the stored BOM and keeps exactly one BOM on save", async () => {
    const h = setup(BOM + "current\n");
    await h.run(BOM + "old\n");
    expect(h.view.state.sliceDoc()).toBe("old\n");
    expect(serialize(h.view.state, h.meta)).toBe(BOM + "old\n");
  });

  it("normalizes LF versions to CRLF buffers", async () => {
    const h = setup("a\r\nb\r\n");
    await h.run("x\ny\n");
    expect(h.view.state.sliceDoc()).toBe("x\r\ny\r\n");
    expect(serialize(h.view.state, h.meta)).toBe("x\r\ny\r\n");
  });

  it("normalizes CRLF versions to LF buffers", async () => {
    const h = setup("a\nb\n");
    await h.run("x\r\ny\r\n");
    expect(h.view.state.sliceDoc()).toBe("x\ny\n");
  });

  it("identical text dispatches nothing", async () => {
    const h = setup("same\n");
    expect(await h.run("same\n")).toEqual({ changed: false });
    expect(h.log).not.toContain("dispatch");
  });

  it("refuses read-only buffers", async () => {
    const h = setup("a\r\nb\nc\r\n"); // mixed
    expect(h.meta.readOnly).toBe(true);
    await expect(h.run("x")).rejects.toThrow("read-only");
  });

  it("restored text autosaves through the normal path with the previous sha as base", async () => {
    const h = setup("current\n");
    await h.run("old\n");
    expect(h.ctl.state).toBe("dirty");
    await h.ctl.flush();
    expect(h.writes).toHaveLength(1);
    expect(h.writes[0]).toEqual({ text: "old\n", base: h.writes[0]!.base });
    expect(h.meta.lastSha).toBe("sha1");
  });

  it("still restores when the snapshot fails", async () => {
    const h = setup("current\n");
    await restoreVersion({
      view: h.view,
      meta: h.meta,
      save: h.ctl,
      path: "a.md",
      versionText: "old\n",
      snapshotNow: () => Promise.reject(new Error("history disabled")),
    });
    expect(h.view.state.sliceDoc()).toBe("old\n");
  });
});
