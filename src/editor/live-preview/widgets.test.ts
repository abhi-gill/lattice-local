import { describe, it, expect, afterEach } from "vitest";
import { cursorCharRight, cursorLineDown } from "@codemirror/commands";
import { EditorView } from "@codemirror/view";
import { baseExtensions } from "../extensions";
import { markdownExtensions } from "../grammar";
import { decoSnapshot, makeView, selectAt, visibleText } from "../testing";
import { livePreview } from "./index";
import { toggleTaskAt } from "./widgets";

let view: EditorView | null = null;
afterEach(() => {
  view?.destroy();
  view = null;
});
function open(text: string, cursor = 0): EditorView {
  view = makeView(text, {
    extensions: baseExtensions({ markdownExtensions, extra: [livePreview()] }),
    selection: { anchor: cursor },
  });
  return view;
}
const widgets = (v: EditorView) => decoSnapshot(v).filter((d) => d.widget).map((d) => `${d.widget}@${d.from}-${d.to}`);

describe("bullets", () => {
  it("-, *, + marks become BulletWidget when the line is inactive", () => {
    const v = open("x\n- a\n* b\n+ c\n", 0);
    expect(widgets(v)).toEqual(["BulletWidget@2-3", "BulletWidget@6-7", "BulletWidget@10-11"]);
  });
  it("the active line shows the raw mark", () => {
    const v = open("x\n- a\n- b\n", 3);
    expect(widgets(v)).toEqual(["BulletWidget@6-7"]);
  });
  it("ordered marks stay text", () => {
    const v = open("x\n1. a\n", 0);
    expect(widgets(v)).toEqual([]);
  });
});

describe("task checkboxes", () => {
  it("replaces the marker with a CheckboxWidget and hides the bullet", () => {
    const v = open("x\n- [ ] a\n", 0);
    expect(widgets(v)).toEqual(["CheckboxWidget@4-7"]);
    expect(visibleText(v)).toBe("x\n a\n");
  });
  it("checked items get cm-task-done", () => {
    const v = open("x\n- [x] done\n", 0);
    expect(decoSnapshot(v).some((d) => d.cls === "cm-task-done")).toBe(true);
  });
  it("toggling changes exactly one character, both directions", () => {
    const v = open("x\n- [ ] a\n", 0);
    toggleTaskAt(v, 4);
    expect(v.state.doc.toString()).toBe("x\n- [x] a\n");
    toggleTaskAt(v, 4);
    expect(v.state.doc.toString()).toBe("x\n- [ ] a\n");
  });
  it("the DOM checkbox mousedown dispatches the toggle", () => {
    const v = open("x\n- [ ] a\n", 0);
    const el = v.dom.querySelector<HTMLElement>(".cm-task-checkbox");
    expect(el).not.toBeNull();
    el!.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }));
    expect(v.state.doc.toString()).toBe("x\n- [x] a\n");
  });
  it("toggle re-reads the doc and refuses a non-marker position", () => {
    const v = open("x\n- [ ] a\n", 0);
    expect(toggleTaskAt(v, 0)).toBe(false);
    expect(v.state.doc.toString()).toBe("x\n- [ ] a\n");
  });
});

describe("horizontal rule", () => {
  it("---, *** become HrWidget when inactive", () => {
    const v = open("a\n\n---\n\n***\n", 0);
    expect(widgets(v)).toEqual(["HrWidget@3-6", "HrWidget@8-11"]);
  });
  it("the active line shows the rule source", () => {
    const v = open("a\n\n---\n", 4);
    expect(widgets(v)).toEqual([]);
  });
});

describe("atomic ranges and selection guard", () => {
  it("replaced widget ranges are registered as atomic ranges", () => {
    const v = open("abcd\n- [ ] t\n", 0);
    const spans: [number, number][] = [];
    for (const src of v.state.facet(EditorView.atomicRanges)) {
      src(v).between(0, v.state.doc.length, (f, t) => void spans.push([f, t]));
    }
    expect(spans).toContainEqual([7, 10]);
  });
  it("vertical motion over a shown widget never rests inside it", () => {
    const v = open("abcd\n- [ ] t\n", 3);
    cursorLineDown(v);
    const head = v.state.selection.main.head;
    expect(head > 7 && head < 10).toBe(false);
  });
  it("arrow-right never leaves the cursor inside a hidden range", () => {
    const v = open("x\n**b** y\n", 0);
    cursorCharRight(v);
    cursorCharRight(v);
    const head = v.state.selection.main.head;
    expect(head).toBe(2); // line start, boundary of the (now revealed) construct
  });
  it("guard snaps an empty cursor inside a shown widget to the nearer boundary", () => {
    const v = open("x\n- [ ] a\n", 0); // marker 4..7
    selectAt(v, 5);
    expect(v.state.selection.main.head).toBe(4);
    selectAt(v, 0);
    selectAt(v, 6);
    expect(v.state.selection.main.head).toBe(7);
  });
  it("guard also covers rules and image chips", () => {
    const v = open("a\n\n---\n![alt](p.png)\n", 0); // rule 3..6, image 7..20
    selectAt(v, 4);
    expect(v.state.selection.main.head).toBe(3);
    selectAt(v, 0);
    selectAt(v, 10);
    expect(v.state.selection.main.head).toBe(7);
  });
  it("guard leaves non-empty selections alone", () => {
    const v = open("x\n- [ ] a\n", 0);
    selectAt(v, 5, 6);
    expect(v.state.selection.main.from).toBe(5);
    expect(v.state.selection.main.to).toBe(6);
  });
  it("guard never rewrites typing", () => {
    const v = open("x\n- [ ] a\n", 0);
    v.dispatch({ changes: { from: 0, insert: "ab" }, selection: { anchor: 2 } });
    expect(v.state.selection.main.head).toBe(2);
  });
  it("guard does not trap the cursor in a revealed (active) construct", () => {
    const v = open("x\n- [ ] a\n", 2);
    selectAt(v, 5);
    expect(v.state.selection.main.head).toBe(5);
  });
});

describe("copy yields source", () => {
  it("a selection spanning hidden markers slices raw source", () => {
    const text = "x\n- [ ] a\n**b** c\n";
    const v = open(text, 0);
    selectAt(v, 1, text.length - 1);
    const r = v.state.selection.main;
    expect(v.state.sliceDoc(r.from, r.to)).toBe(text.slice(1, text.length - 1));
    expect(v.state.doc.toString()).toBe(text);
  });
});

describe("DOM safety", () => {
  it("image chip uses textContent, never markup", () => {
    const v = open('![<img src=x onerror=alert(1)>](p.png)\n\nz', 40);
    expect(v.dom.querySelector(".cm-image-chip img")).toBeNull();
  });
});
