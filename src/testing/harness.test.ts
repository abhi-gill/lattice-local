import { describe, it, expect } from "vitest";
import { MemoryVault, STALE_MESSAGE } from "./memory-vault";
import { installMockIpc, registerMockCommand, sendChannelMessage } from "./mock-ipc";
import { Channel, invoke } from "@tauri-apps/api/core";
import { Decoration, EditorView, WidgetType } from "@codemirror/view";
import { RangeSetBuilder } from "@codemirror/state";
import { makeState, makeView, decoSnapshot, visibleText, selectAt } from "../editor/testing";

describe("MemoryVault", () => {
  it("identical write is a no-op and does not count", async () => {
    const v = new MemoryVault();
    v.seed("a.md", "hello\n");
    const n = await v.readNote("a.md");
    const r = await v.write("a.md", "hello\n", n.sha256);
    expect(r).toEqual({ sha256: n.sha256, wrote: false });
    expect(v.writeCount).toBe(0);
  });

  it("stale base rejects with the exact conflict string", async () => {
    const v = new MemoryVault();
    v.seed("a.md", "x");
    await expect(v.write("a.md", "y", "0".repeat(64))).rejects.toBe(STALE_MESSAGE);
    expect(STALE_MESSAGE).toBe("file changed on disk since it was read");
  });

  it("keeps the BOM inside text and reports eol/finalNewline", async () => {
    const v = new MemoryVault();
    v.seed("b.md", "﻿a\r\nb\r\n");
    const n = await v.readNote("b.md");
    expect(n.bom).toBe(true);
    expect(n.text.charCodeAt(0)).toBe(0xfeff);
    expect(n.eol).toBe("crlf");
    expect(n.finalNewline).toBe(true);
    expect(n.sha256).toMatch(/^[0-9a-f]{64}$/);
  });

  it("detects mixed and cr eol; real write increments writeCount", async () => {
    const v = new MemoryVault();
    v.seed("m.md", "a\r\nb\n");
    v.seed("c.md", "a\rb");
    expect((await v.readNote("m.md")).eol).toBe("mixed");
    const c = await v.readNote("c.md");
    expect(c.eol).toBe("cr");
    expect(c.finalNewline).toBe(false);
    const w = await v.write("c.md", "new", c.sha256);
    expect(w.wrote).toBe(true);
    expect(v.writeCount).toBe(1);
    expect(v.text("c.md")).toBe("new");
  });
});

describe("mock ipc", () => {
  it("unhandled command throws loudly", async () => {
    installMockIpc();
    await expect(invoke("nope_cmd")).rejects.toThrow("mock: unhandled command nope_cmd");
  });

  it("delivers registered handlers and Channel messages in order", async () => {
    installMockIpc();
    let chan: unknown;
    registerMockCommand("stream", (a) => {
      chan = a.onEvent;
      return "ok";
    });
    const got: unknown[] = [];
    const ch = new Channel<string>((m) => got.push(m));
    expect(await invoke("stream", { onEvent: ch })).toBe("ok");
    expect(String(chan)).toMatch(/^__CHANNEL__:\d+$/);
    sendChannelMessage(chan, "one");
    sendChannelMessage(chan, "two");
    expect(got).toEqual(["one", "two"]);
  });
});

class Chip extends WidgetType {
  toDOM() {
    return document.createElement("span");
  }
}

function sampleDecos() {
  // "# hi **b**": line deco on 0, replace "# " (0-2), mark "b" with class (6-7), widget at 10
  const b = new RangeSetBuilder<Decoration>();
  b.add(0, 0, Decoration.line({ class: "h1" }));
  b.add(0, 2, Decoration.replace({}));
  b.add(6, 9, Decoration.mark({ class: "strong" }));
  b.add(10, 10, Decoration.widget({ widget: new Chip(), side: 1 }));
  return EditorView.decorations.of(b.finish());
}

describe("editor test helpers", () => {
  it("snapshots mark, replace, line and widget decorations", () => {
    const state = makeState("# hi **b**!", { extensions: [sampleDecos()] });
    expect(decoSnapshot(state)).toEqual([
      { from: 0, to: 0, kind: "line", cls: "h1" },
      { from: 0, to: 2, kind: "replace" },
      { from: 6, to: 9, kind: "mark", cls: "strong" },
      { from: 10, to: 10, kind: "widget", widget: "Chip" },
    ]);
  });

  it("resolves function-provided decoration sets with the view", () => {
    const view = makeView("abc", {
      extensions: [EditorView.decorations.of(() => Decoration.set([Decoration.mark({ class: "m" }).range(0, 2)]))],
    });
    expect(decoSnapshot(view)).toEqual([{ from: 0, to: 2, kind: "mark", cls: "m" }]);
    view.destroy();
  });

  it("visibleText drops replaced ranges; selectAt moves the selection", () => {
    const view = makeView("# hi **b**!", { extensions: [sampleDecos()] });
    expect(visibleText(view)).toBe("hi **b**!");
    selectAt(view, 3, 5);
    expect(view.state.selection.main.from).toBe(3);
    expect(view.state.selection.main.to).toBe(5);
    view.destroy();
  });

  it("crlf option sets the line separator", () => {
    const state = makeState("a\r\nb", { eol: "crlf" });
    expect(state.doc.lines).toBe(2);
  });
});
