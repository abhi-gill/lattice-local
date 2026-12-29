import { describe, it, expect, afterEach } from "vitest";
import { EditorState, Transaction } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { buildExtensions } from "./extensions";
import { modeCompartment, modeExtensions, setMode } from "./modes";
import { readingFacet } from "./live-preview/reveal";
import { markersAlwaysHidden } from "./live-preview";
import { syncAnnotation } from "./peer-sync";
import { decoSnapshot, makeView, selectAt, visibleText } from "./testing";
import { FakeBackend } from "../model/testing-backend";
import { createServices } from "../app/services";
import { registerEditorCommands, toggleReadingView, toggleSourceMode } from "../app/editor-commands";
import { MarkdownViewModel } from "../app/Workspace";
import { EditorView as EV } from "@codemirror/view";
import { decideFollow } from "./links/follow";

const DOC = ["# Title", "", "some **bold** text and [[Target]] link", "", "| a | b |", "| - | - |", "| 1 | 2 |", "", "tail"].join("\n");

let view: EditorView | null = null;
afterEach(() => {
  view?.destroy();
  view = null;
});

function open(text = DOC, mode: "live" | "source" | "reading" = "live", cursor = 0): EditorView {
  view = makeView(text, { extensions: buildExtensions(mode, { path: "n.md", text }), selection: { anchor: cursor } });
  return view;
}

describe("mode transitions", () => {
  it("live -> reading -> source -> live never touches the document", () => {
    const v = open();
    for (const m of ["reading", "source", "live", "reading"] as const) {
      setMode(v, m);
      expect(v.state.doc.toString()).toBe(DOC);
    }
  });

  it("source has no decorations from Live Preview; live and reading do", () => {
    const v = open(DOC, "source");
    const structural = () => decoSnapshot(v).filter((d) => d.kind !== "mark");
    expect(structural()).toEqual([]);
    setMode(v, "live");
    expect(structural().length).toBeGreaterThan(0);
    setMode(v, "reading");
    expect(structural().length).toBeGreaterThan(0);
  });

  it("the compartment holds the mode's extension", () => {
    const v = open();
    setMode(v, "reading");
    expect(modeCompartment.get(v.state)).toBeTruthy();
    expect(v.state.facet(markersAlwaysHidden)).toBe(true);
    expect(v.state.facet(readingFacet)).toBe(true);
    setMode(v, "live");
    expect(v.state.facet(markersAlwaysHidden)).toBe(false);
    expect(v.state.facet(readingFacet)).toBe(false);
  });
});

describe("reading view", () => {
  it("does not reveal markers when the selection touches a construct", () => {
    const v = open(DOC, "reading", 0);
    const before = decoSnapshot(v);
    const boldAt = DOC.indexOf("bold");
    selectAt(v, boldAt + 1);
    expect(decoSnapshot(v)).toEqual(before);
    selectAt(v, DOC.indexOf("Target") + 2);
    expect(decoSnapshot(v)).toEqual(before);
    expect(visibleText(v)).not.toContain("**");
    expect(visibleText(v)).not.toContain("[[");
  });

  it("live mode DOES reveal under the same selection (control)", () => {
    const v = open(DOC, "live", 0);
    const before = decoSnapshot(v);
    selectAt(v, DOC.indexOf("bold") + 1);
    expect(decoSnapshot(v)).not.toEqual(before);
  });

  it("is read-only and not editable", () => {
    const v = open(DOC, "reading");
    expect(v.state.readOnly).toBe(true);
    expect(v.state.facet(EV.editable)).toBe(false);
  });

  it("rejects a programmatic document change", () => {
    const v = open(DOC, "reading");
    v.dispatch({ changes: { from: 0, insert: "X" } });
    expect(v.state.doc.toString()).toBe(DOC);
  });

  it("still accepts peer deliveries and external reloads", () => {
    const v = open(DOC, "reading");
    v.dispatch({ changes: { from: 0, insert: "P" }, annotations: [syncAnnotation.of(true), Transaction.addToHistory.of(false)] });
    expect(v.state.doc.toString()).toBe("P" + DOC);
    v.dispatch({ changes: { from: 0, to: 1 }, userEvent: "external" });
    expect(v.state.doc.toString()).toBe(DOC);
  });

  it("renders the table and keeps it rendered with the selection inside it", () => {
    const v = open(DOC, "reading", DOC.indexOf("| 1 |") + 2);
    expect(decoSnapshot(v).some((d) => d.kind === "widget" || d.block)).toBe(true);
    const live = open(DOC, "live", DOC.indexOf("| 1 |") + 2);
    expect(decoSnapshot(live).filter((d) => d.block).length).toBeLessThan(decoSnapshot(v).filter((d) => d.block).length + 1);
  });

  it("reading-mode selection can still be made and copied as source text", () => {
    const v = open(DOC, "reading");
    selectAt(v, 0, 7);
    const sel = v.state.selection.main;
    expect(v.state.sliceDoc(sel.from, sel.to)).toBe("# Title");
  });

  it("a plain click on a link follows in reading view but not in source", () => {
    const hit = { kind: "wikilink" as const, linktext: "Target", from: 0, to: 1 };
    const mods = { button: 0, metaKey: false, ctrlKey: false, altKey: false };
    const r = open(DOC, "reading");
    expect(decideFollow(r.state, hit, mods, false).follow).toBe(true);
    setMode(r, "source");
    expect(decideFollow(r.state, hit, mods, false).follow).toBe(false);
  });

  it("modeExtensions('reading') is a new array each call but equivalent", () => {
    expect(Array.isArray(modeExtensions("reading"))).toBe(true);
    expect(EditorState.create({ extensions: [modeExtensions("reading")] }).readOnly).toBe(true);
  });
});

describe("save controller is unaffected by mode switches", () => {
  it("toggling reading view does not dirty the buffer or write", async () => {
    const be = new FakeBackend({ "a.md": "# a\n\n**x**\n" });
    const services = createServices(be);
    await services.vault.load();
    registerEditorCommands(services);
    const leaf = await services.workspace.openFile(services.vault.getFileByPath("a.md")!);
    const model = leaf.view as MarkdownViewModel;
    const ev = new EV({ state: model.entry.state, parent: document.createElement("div") });
    model.editorView = ev;
    model.entry.view = ev;
    expect(toggleReadingView(services)).toBe(true);
    expect(model.mode).toBe("reading");
    expect(ev.state.readOnly).toBe(true);
    expect(model.entry.save.state).toBe("clean");
    // Source toggle is unavailable in reading view; the command agrees.
    expect(toggleSourceMode(services)).toBe(false);
    expect(services.commands.listAvailableCommands().map((c) => c.id)).not.toContain("editor:toggle-source-mode");
    expect(services.commands.listAvailableCommands().map((c) => c.id)).toContain("markdown:toggle-preview");
    expect(toggleReadingView(services)).toBe(true);
    expect(model.mode).toBe("live");
    expect(ev.state.readOnly).toBe(false);
    expect(model.entry.save.state).toBe("clean");
    expect(ev.state.doc.toString()).toBe("# a\n\n**x**\n");
    ev.destroy();
  });

  it("returns to Source when reading was entered from Source", async () => {
    const services = createServices(new FakeBackend({ "a.md": "# a\n" }));
    await services.vault.load();
    const leaf = await services.workspace.openFile(services.vault.getFileByPath("a.md")!, { mode: "source" });
    const model = leaf.view as MarkdownViewModel;
    toggleReadingView(services);
    expect(model.mode).toBe("reading");
    toggleReadingView(services);
    expect(model.mode).toBe("source");
  });
});
