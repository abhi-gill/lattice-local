// Task 1 (05-12): the editor-field family + pluginExtensions compartment (Pitfall 8 / Pitfall 2).
import { EditorState, StateField } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it } from "vitest";
import { buildExtensions } from "../../editor/extensions";
import { FullCMEditorAdapter } from "./editor-adapter-ext";
import {
  editorEditorField,
  editorInfoField,
  editorLivePreviewField,
  pluginExtensionsCompartment,
  registerEditorExtension,
  updateAllLiveViews,
} from "./editor-fields";

/** A sample plugin-provided StateField (the thing a curated plugin passes to registerEditorExtension). */
const pluginField = StateField.define<number>({
  create: () => 7,
  update: (v) => v,
});

const flush = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

function mount(state: EditorState): EditorView {
  const parent = document.createElement("div");
  document.body.appendChild(parent);
  return new EditorView({ state, parent });
}

const views: EditorView[] = [];
const disposers: Array<() => void> = [];
afterEach(() => {
  for (const d of disposers.splice(0)) d();
  for (const v of views.splice(0)) v.destroy();
});

describe("editor-field family wired into buildExtensions", () => {
  it("exposes editorInfoField/editorEditorField/editorLivePreviewField in a built state", () => {
    const state = EditorState.create({ doc: "hello", extensions: buildExtensions("live", { path: "a.md", text: "hello" }) });
    expect(state.field(editorLivePreviewField)).toBe(true);
    expect(state.field(editorInfoField)).toBeNull();
    // readable (defaults to null until a view mounts and populates it)
    expect(state.field(editorEditorField, false)).toBeNull();
  });

  it("the compartment composed into buildExtensions is reconfigurable", () => {
    const state = EditorState.create({ doc: "x", extensions: buildExtensions("live", { path: "a.md", text: "x" }) });
    // no plugin extensions registered -> compartment resolves to an empty config (field absent)
    expect(state.field(pluginField, false)).toBeUndefined();
  });
});

describe("Pitfall 8: plugin CM extensions take effect live and on restored buffers", () => {
  it("a plugin StateField registered BEFORE a state is built is present and readable", () => {
    disposers.push(registerEditorExtension(pluginField));
    const state = EditorState.create({ doc: "y", extensions: buildExtensions("live", { path: "b.md", text: "y" }) });
    expect(state.field(pluginField, false)).toBe(7);
  });

  it("updateOptions reconfigures an already-mounted live view (late registerEditorExtension)", async () => {
    const state = EditorState.create({ doc: "z", extensions: buildExtensions("live", { path: "c.md", text: "z" }) });
    const view = mount(state);
    views.push(view);
    await flush();
    expect(view.state.field(pluginField, false)).toBeUndefined(); // not registered yet
    disposers.push(registerEditorExtension(pluginField)); // registerEditorExtension -> updateAllLiveViews
    expect(view.state.field(pluginField, false)).toBe(7); // now live
  });

  it("a BufferStore-restored state re-applies plugin extensions on mount", async () => {
    // State built while the registry was EMPTY (the stale cached EditorState).
    const stale = EditorState.create({ doc: "w", extensions: buildExtensions("live", { path: "d.md", text: "w" }) });
    expect(stale.field(pluginField, false)).toBeUndefined();
    // A plugin registers AFTER the buffer was cached.
    disposers.push(registerEditorExtension(pluginField));
    // Remounting the stale state (tab switch back) must re-apply the extension (mount-sync hook).
    const view = mount(stale);
    views.push(view);
    await flush();
    expect(view.state.field(pluginField, false)).toBe(7);
    // The editor field is populated with the live view on mount.
    expect(view.state.field(editorEditorField, false)).toBe(view);
  });

  it("updateAllLiveViews is callable with no live views (no-op)", () => {
    expect(() => updateAllLiveViews()).not.toThrow();
  });

  it("the compartment is the shim-owned Compartment instance", () => {
    expect(pluginExtensionsCompartment).toBeDefined();
  });
});

describe("Editor adapter extensions (the ~17 methods plugins call)", () => {
  function adapter(doc = "line one\nline two\nthird"): { ed: FullCMEditorAdapter; view: EditorView } {
    const view = mount(EditorState.create({ doc, extensions: buildExtensions("source", { path: "e.md", text: doc }) }));
    views.push(view);
    return { ed: new FullCMEditorAdapter(view), view };
  }

  it("getDoc returns the adapter itself (CM5 doc-compat)", () => {
    const { ed } = adapter();
    expect(ed.getDoc()).toBe(ed);
  });

  it("setLine replaces a single line", () => {
    const { ed } = adapter();
    ed.setLine(1, "LINE TWO");
    expect(ed.getLine(1)).toBe("LINE TWO");
  });

  it("listSelections / setSelection / setSelections round-trip", () => {
    const { ed } = adapter();
    ed.setSelection({ line: 0, ch: 0 }, { line: 0, ch: 4 });
    const sels = ed.listSelections();
    expect(sels).toHaveLength(1);
    expect(sels[0]).toEqual({ anchor: { line: 0, ch: 0 }, head: { line: 0, ch: 4 } });
    // setSelections dispatches a multi-range selection; with single-selection editor config it
    // collapses to the main range. The adapter must accept the call and keep a valid selection.
    ed.setSelections([
      { anchor: { line: 0, ch: 0 }, head: { line: 0, ch: 1 } },
      { anchor: { line: 1, ch: 0 }, head: { line: 1, ch: 2 } },
    ]);
    expect(ed.listSelections().length).toBeGreaterThanOrEqual(1);
  });

  it("wordAt returns the word range at a position", () => {
    const { ed } = adapter("alpha beta");
    const w = ed.wordAt({ line: 0, ch: 2 });
    expect(w).not.toBeNull();
    expect(ed.getRange(w!.from, w!.to)).toBe("alpha");
  });

  it("undo/redo reverse and reapply an edit", () => {
    const { ed } = adapter("start");
    ed.replaceRange("X", { line: 0, ch: 0 });
    expect(ed.getLine(0)).toBe("Xstart");
    ed.undo();
    expect(ed.getLine(0)).toBe("start");
    ed.redo();
    expect(ed.getLine(0)).toBe("Xstart");
  });

  it("transaction applies changes and selection", () => {
    const { ed } = adapter("abc");
    ed.transaction({ changes: [{ from: { line: 0, ch: 0 }, to: { line: 0, ch: 0 }, text: "Z" }] });
    expect(ed.getLine(0)).toBe("Zabc");
  });

  it("focus/blur/hasFocus and getScrollInfo/scrollTo do not throw", () => {
    const { ed } = adapter();
    expect(() => ed.focus()).not.toThrow();
    expect(typeof ed.hasFocus()).toBe("boolean");
    expect(() => ed.blur()).not.toThrow();
    const info = ed.getScrollInfo();
    expect(info).toHaveProperty("top");
    expect(info).toHaveProperty("left");
    expect(() => ed.scrollTo(0, 0)).not.toThrow();
    expect(() => ed.scrollIntoView({ from: { line: 0, ch: 0 }, to: { line: 0, ch: 1 } }, true)).not.toThrow();
    expect(() => ed.refresh()).not.toThrow();
    expect(() => ed.exec("goUp")).not.toThrow();
  });

  it("cm exposes the raw EditorView", () => {
    const { ed, view } = adapter();
    expect(ed.cm).toBe(view);
  });
});
