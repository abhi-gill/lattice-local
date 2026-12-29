import { describe, expect, it } from "vitest";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { CMEditorAdapter } from "./editor-adapter";
import { baseExtensions, buildExtensions } from "./extensions";
import { makeView } from "./testing";

function adapter(text: string, eol: "lf" | "crlf" = "lf") {
  const view = makeView(text, { eol });
  return { view, ed: new CMEditorAdapter(view) };
}

describe("CMEditorAdapter", () => {
  it("reads lines and counts (LF)", () => {
    const { ed } = adapter("a\nbb\nccc");
    expect(ed.lineCount()).toBe(3);
    expect(ed.lastLine()).toBe(2);
    expect(ed.getLine(1)).toBe("bb");
    expect(ed.getValue()).toBe("a\nbb\nccc");
  });

  it("getValue honors CRLF", () => {
    const { ed } = adapter("a\r\nb", "crlf");
    expect(ed.getValue()).toBe("a\r\nb");
    expect(ed.lineCount()).toBe(2);
  });

  it("replaceRange inserting \\n in a CRLF doc yields the CRLF line break", () => {
    const { ed, view } = adapter("ab\r\ncd", "crlf");
    ed.replaceRange("X\nY", { line: 0, ch: 1 });
    expect(view.state.sliceDoc()).toBe("aX\r\nYb\r\ncd");
    expect(view.state.sliceDoc()).not.toMatch(/[^\r]\n/);
  });

  it("setValue in a CRLF doc normalises newlines", () => {
    const { ed, view } = adapter("x", "crlf");
    ed.setValue("1\n2\n3");
    expect(view.state.sliceDoc()).toBe("1\r\n2\r\n3");
  });

  it("posToOffset and offsetToPos are inverse on multi-line docs", () => {
    const { ed, view } = adapter("hello\n\nworld wide\nz");
    for (let o = 0; o <= view.state.doc.length; o++) {
      expect(ed.posToOffset(ed.offsetToPos(o))).toBe(o);
    }
    expect(ed.offsetToPos(8)).toEqual({ line: 2, ch: 1 });
    expect(ed.posToOffset({ line: 2, ch: 5 })).toBe(12);
  });

  it("clamps out-of-range positions", () => {
    const { ed } = adapter("ab\ncd");
    expect(ed.posToOffset({ line: 99, ch: 99 })).toBe(5);
    expect(ed.posToOffset({ line: 0, ch: 99 })).toBe(2);
    expect(ed.getLine(9)).toBe("");
  });

  it("getCursor from/to/head and selection helpers", () => {
    const view = makeView("one\ntwo", { selection: { anchor: 6, head: 1 } });
    const ed = new CMEditorAdapter(view);
    expect(ed.getCursor("from")).toEqual({ line: 0, ch: 1 });
    expect(ed.getCursor("to")).toEqual({ line: 1, ch: 2 });
    expect(ed.getCursor()).toEqual({ line: 0, ch: 1 });
    expect(ed.getCursor("anchor")).toEqual({ line: 1, ch: 2 });
    expect(ed.somethingSelected()).toBe(true);
    expect(ed.getSelection()).toBe("ne\ntw");
  });

  it("setCursor and replaceSelection", () => {
    const { ed, view } = adapter("abc");
    ed.setCursor({ line: 0, ch: 1 });
    expect(view.state.selection.main.head).toBe(1);
    ed.replaceSelection("ZZ");
    expect(view.state.sliceDoc()).toBe("aZZbc");
    expect(ed.somethingSelected()).toBe(false);
  });

  it("getRange and replaceRange with a to position dispatch a docChanged transaction", () => {
    const { ed, view } = adapter("hello world");
    let changed = false;
    const v2 = new EditorView({
      state: EditorState.create({
        doc: "hello world",
        extensions: [EditorView.updateListener.of((u) => (changed ||= u.docChanged))],
      }),
    });
    const ed2 = new CMEditorAdapter(v2);
    expect(ed.getRange({ line: 0, ch: 6 }, { line: 0, ch: 11 })).toBe("world");
    ed2.replaceRange("there", { line: 0, ch: 6 }, { line: 0, ch: 11 });
    expect(v2.state.sliceDoc()).toBe("hello there");
    expect(changed).toBe(true);
    view.destroy();
    v2.destroy();
  });
});

describe("extensions", () => {
  it("baseExtensions is stable and appends extra", () => {
    const marker = EditorView.editable.of(true);
    expect(baseExtensions().length).toBe(baseExtensions({ extra: [] }).length);
    expect(baseExtensions({ extra: [marker] }).length).toBe(baseExtensions().length + 1);
    // buildExtensions adds the link group (path facet, follow handlers), the indentUnit, the Live
    // Preview compartment (+3), plus the 05-12 plugin-host bundle: the three editor fields, the
    // pluginExtensions compartment, and the mount-sync ViewPlugin (+5).
    expect(buildExtensions("live").length).toBe(baseExtensions().length + 3 + 5);
  });

  it("builds a working state", () => {
    const s = EditorState.create({ doc: "# hi\n", extensions: buildExtensions("source", undefined, {}) });
    expect(s.doc.toString()).toBe("# hi\n");
  });
});
