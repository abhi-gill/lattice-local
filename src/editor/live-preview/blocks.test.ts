import { afterEach, describe, expect, it } from "vitest";
import type { EditorView } from "@codemirror/view";
import { EditorView as EV } from "@codemirror/view";
import { baseExtensions } from "../extensions";
import { markdownExtensions } from "../grammar";
import { decoSnapshot, makeView, selectAt } from "../testing";
import { livePreview } from "./index";
import { renderInline } from "./render-inline";
import { parseTable, splitRow, TableWidget } from "./table-widget";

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

const TABLE = "| a | b |\n|:--|--:|\n| **x** | [[N]] |\n| y | z |";
const DOC = "intro\n\n" + TABLE + "\n\noutro";
const TSTART = 7;
const TEND = TSTART + TABLE.length;
const blockReplaces = (v: EditorView) => decoSnapshot(v).filter((d) => d.kind === "replace" && d.block);

describe("table block decorations", () => {
  it("cursor outside: one block replace over the whole table", () => {
    const v = open(DOC, 0);
    const r = blockReplaces(v);
    expect(r).toHaveLength(1);
    expect([r[0].from, r[0].to, r[0].widget]).toEqual([TSTART, TEND, "TableWidget"]);
    expect(decoSnapshot(v).filter((d) => d.cls === "cm-table-source")).toHaveLength(0);
  });
  it("cursor inside: no replace, every table line is a cm-table-source line", () => {
    const v = open(DOC, TSTART + 3);
    expect(blockReplaces(v)).toHaveLength(0);
    expect(decoSnapshot(v).filter((d) => d.cls === "cm-table-source")).toHaveLength(4);
  });
  it("touch is inclusive at both ends", () => {
    expect(blockReplaces(open(DOC, TSTART))).toHaveLength(0);
    view?.destroy();
    expect(blockReplaces(open(DOC, TEND))).toHaveLength(0);
  });
  it("one position outside on each side renders", () => {
    expect(blockReplaces(open(DOC, TSTART - 1))).toHaveLength(1);
    view?.destroy();
    expect(blockReplaces(open(DOC, TEND + 1))).toHaveLength(1);
  });
  it("keyboard/selection into the table toggles reveal and back", () => {
    const v = open(DOC, 0);
    expect(blockReplaces(v)).toHaveLength(1);
    selectAt(v, TSTART + 2);
    expect(blockReplaces(v)).toHaveLength(0);
    selectAt(v, 0);
    expect(blockReplaces(v)).toHaveLength(1);
  });
  it("a selection range overlapping the table from outside reveals it", () => {
    const v = open(DOC, 0);
    selectAt(v, 2, TSTART + 4);
    expect(blockReplaces(v)).toHaveLength(0);
  });
  it("a header without a delimiter row is plain text", () => {
    const v = open("| a | b |\n| c | d |\n\nx", 20);
    expect(blockReplaces(v)).toHaveLength(0);
    expect(decoSnapshot(v).filter((d) => d.cls === "cm-table-source")).toHaveLength(0);
  });
  it("the table replace is registered as an atomic range", () => {
    const v = open(DOC, 0);
    let found = false;
    for (const src of v.state.facet(EV.atomicRanges)) {
      src(v).between(0, v.state.doc.length, (f, t) => {
        if (f === TSTART && t === TEND) found = true;
      });
    }
    expect(found).toBe(true);
  });
  it("no function-provided source yields a block decoration", () => {
    const v = open(DOC, 0);
    for (const src of v.state.facet(EV.decorations)) {
      if (typeof src !== "function") continue;
      src(v).between(0, v.state.doc.length, (_f, _t, d) => {
        expect((d as unknown as { block?: boolean }).block ?? false).toBe(false);
      });
    }
    // and the block replace is a direct (non-function) source
    const direct = v.state.facet(EV.decorations).filter((s) => typeof s !== "function");
    let direct_block = 0;
    for (const s of direct) s.between(0, v.state.doc.length, (_f, _t, d) => { if ((d as unknown as { block?: boolean }).block) direct_block++; });
    expect(direct_block).toBe(1);
  });
  it("does not change the document", () => {
    const v = open(DOC, 0);
    expect(v.state.doc.toString()).toBe(DOC);
  });
  it("a table inside a blockquote is left as source", () => {
    const v = open("> | a | b |\n> |---|---|\n> | 1 | 2 |\n", 0);
    expect(blockReplaces(v)).toHaveLength(0);
  });
  it("editing text elsewhere keeps an equal widget (eq)", () => {
    const v = open(DOC, 0);
    const before = decoSnapshot(v).find((d) => d.block);
    expect(before).toBeTruthy();
    expect(new TableWidget(TABLE).eq(new TableWidget(TABLE))).toBe(true);
    expect(new TableWidget(TABLE).eq(new TableWidget(TABLE.replace("y", "q")))).toBe(false);
  });
});

describe("TableWidget DOM", () => {
  it("builds thead/tbody with alignment from the delimiter row", () => {
    const v = open(DOC, 0);
    const dom = new TableWidget(TABLE).toDOM(v);
    const ths = dom.querySelectorAll("th");
    const tds = dom.querySelectorAll("tbody td");
    expect(ths).toHaveLength(2);
    expect(tds).toHaveLength(4);
    expect((ths[0] as HTMLElement).style.textAlign).toBe("left");
    expect((ths[1] as HTMLElement).style.textAlign).toBe("right");
    expect(dom.querySelectorAll("tbody tr")).toHaveLength(2);
  });
  it("cell content is inline-rendered: strong and wikilink span", () => {
    const v = open(DOC, 0);
    const dom = new TableWidget(TABLE).toDOM(v);
    expect(dom.querySelector("strong")?.textContent).toBe("x");
    const wl = dom.querySelector("span.cm-wikilink");
    expect(wl?.getAttribute("data-link")).toBe("N");
    expect(wl?.textContent).toBe("N");
  });
  it("mousedown moves the cursor to the table start", () => {
    const v = open(DOC, 0);
    v.dom.ownerDocument.body.appendChild(v.dom);
    const dom = v.dom.querySelector(".cm-table-widget") as HTMLElement;
    expect(dom).toBeTruthy();
    dom.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }));
    expect(v.state.selection.main.head).toBe(TSTART);
    expect(blockReplaces(v)).toHaveLength(0);
    v.dom.remove();
  });
  it("ignoreEvent is false for mouse events only", () => {
    const w = new TableWidget(TABLE);
    expect(w.ignoreEvent(new MouseEvent("mousedown"))).toBe(false);
    expect(w.ignoreEvent(new KeyboardEvent("keydown"))).toBe(true);
  });
  it("estimatedHeight is rows * 28", () => {
    expect(new TableWidget(TABLE).estimatedHeight).toBe(3 * 28);
  });
});

describe("table parsing and inline rendering", () => {
  it("splits cells on unescaped pipes with optional outer pipes", () => {
    expect(splitRow("| a | b |")).toEqual(["a", "b"]);
    expect(splitRow("a | b")).toEqual(["a", "b"]);
    expect(splitRow("| a \\| b | c |")).toEqual(["a \\| b", "c"]);
    expect(splitRow("| a | |")).toEqual(["a", ""]);
  });
  it("parses alignments", () => {
    expect(parseTable("|a|b|c|d|\n|:-|:-:|-:|-|\n").aligns).toEqual(["left", "center", "right", null]);
  });
  it("renders script text as inert text nodes", () => {
    const frag = renderInline("<img src=x onerror=alert(1)> <script>x</script>");
    const host = document.createElement("div");
    host.appendChild(frag);
    expect(host.querySelector("img")).toBeNull();
    expect(host.querySelector("script")).toBeNull();
    expect(host.textContent).toContain("<script>");
  });
  it("links carry data-href only, no href/src", () => {
    const host = document.createElement("div");
    host.appendChild(renderInline("[t](javascript:alert(1))"));
    const s = host.querySelector("span.cm-link");
    expect(s?.getAttribute("data-href")).toBe("javascript:alert(1)");
    expect(s?.hasAttribute("href")).toBe(false);
    expect(s?.textContent).toBe("t");
    expect(host.querySelector("a")).toBeNull();
  });
  it("strike, code, em and highlight", () => {
    const host = document.createElement("div");
    host.appendChild(renderInline("~~s~~ `c` *e* ==h=="));
    expect(host.querySelector("del")?.textContent).toBe("s");
    expect(host.querySelector("code")?.textContent).toBe("c");
    expect(host.querySelector("em")?.textContent).toBe("e");
    expect(host.querySelector("mark")?.textContent).toBe("h");
  });
});

// ---- Task 2: callouts, lists, code ----
import { EditorState } from "@codemirror/state";
import { indentUnit } from "@codemirror/language";
import { indentLess, indentMore } from "@codemirror/commands";
import { buildExtensions } from "../extensions";
import { calloutKind } from "./callouts";
import { detectIndentUnit } from "./lists";
import { markersAlwaysHidden } from "./reveal";

const lineCls = (v: EditorView) => decoSnapshot(v).filter((d) => d.kind === "line" && d.cls).map((d) => `${d.cls}@${d.from}`);
const iconReplaces = (v: EditorView) => decoSnapshot(v).filter((d) => d.kind === "replace" && d.widget === "CalloutIconWidget");

describe("callouts", () => {
  it("styles every line of the quote and marks the first as the title", () => {
    const doc = "> [!warning] Careful\n> body one\n> body two\n\nafter";
    const v = open(doc, doc.length);
    const c = lineCls(v).filter((x) => x.startsWith("cm-callout"));
    expect(c).toEqual(["cm-callout cm-callout-warning cm-callout-title@0", "cm-callout cm-callout-warning@21", "cm-callout cm-callout-warning@32"]);
  });
  it("replaces the [!type] token with an icon widget when the cursor is away", () => {
    const doc = "> [!tip] Hello\n> x\n\nz";
    const v = open(doc, doc.length);
    const r = iconReplaces(v);
    expect(r).toHaveLength(1);
    expect(doc.slice(r[0].from, r[0].to)).toBe("[!tip]");
  });
  it("reveals the token when the cursor is on the first line", () => {
    const doc = "> [!tip] Hello\n> x\n\nz";
    const v = open(doc, 5);
    expect(iconReplaces(v)).toHaveLength(0);
    expect(lineCls(v).some((x) => x.includes("cm-callout-title"))).toBe(true);
  });
  it("a body-line cursor does not reveal the first-line token", () => {
    const doc = "> [!tip] Hello\n> x\n\nz";
    const v = open(doc, 18);
    expect(iconReplaces(v)).toHaveLength(1);
  });
  it("unknown types fall back to note styling; aliases map to canonical", () => {
    const v = open("> [!zzz] T\n> b\n\nq", 17);
    expect(lineCls(v).some((x) => x.includes("cm-callout-note"))).toBe(true);
    expect(calloutKind("Summary")).toBe("abstract");
    expect(calloutKind("tip")).toBe("tip");
    expect(calloutKind("nope")).toBe("note");
  });
  it("a foldable marker is included in the replaced token", () => {
    const doc = "> [!note]- Folded\n> hidden?\n\nq";
    const v = open(doc, doc.length);
    const r = iconReplaces(v);
    expect(doc.slice(r[0].from, r[0].to)).toBe("[!note]-");
  });
  it("an empty title is shown by the widget as the capitalized type", () => {
    const doc = "> [!info]\n> body\n\nq";
    const v = open(doc, doc.length);
    const w = v.dom.ownerDocument.body.appendChild(v.dom).querySelector(".cm-callout-title-text");
    expect(w?.textContent).toBe("Info");
    v.dom.remove();
  });
  it("a plain blockquote is not a callout", () => {
    const v = open("> just a quote\n\nq", 16);
    expect(lineCls(v).filter((x) => x.startsWith("cm-callout"))).toEqual([]);
  });
  it("does not change the document", () => {
    const doc = "> [!bug] B\n> x\n";
    expect(open(doc, 0).state.doc.toString()).toBe(doc);
  });
});

describe("nested lists", () => {
  const depths = (v: EditorView) => lineCls(v).filter((x) => x.startsWith("cm-list-line")).map((x) => /depth-(\d)/.exec(x)![1]);
  it("computes depth from the tree for nested bullets", () => {
    const v = open("- a\n  - b\n    - c\n- d\n", 0);
    expect(depths(v)).toEqual(["1", "2", "3", "1"]);
  });
  it("covers ordered-in-bullet and tasks", () => {
    const v = open("- a\n  1. b\n  2. c\n- [ ] t\n", 0);
    expect(depths(v)).toEqual(["1", "2", "2", "1"]);
  });
  it("tab- and space-indented documents produce equal depths", () => {
    const tabs = depths(open("- a\n\t- b\n\t\t- c\n", 0));
    view?.destroy();
    const spaces = depths(open("- a\n  - b\n    - c\n", 0));
    expect(tabs).toEqual(spaces);
    expect(tabs).toEqual(["1", "2", "3"]);
  });
  it("applies the CSS variable through the style attribute", () => {
    const v = open("- a\n  - b\n", 0);
    v.dom.ownerDocument.body.appendChild(v.dom);
    const el = v.dom.querySelectorAll(".cm-list-line");
    expect((el[1] as HTMLElement).getAttribute("style")).toContain("--list-depth: 2");
    v.dom.remove();
  });
  it("lines outside lists get nothing", () => {
    const v = open("para\n\n- a\n\nafter", 0);
    expect(depths(v)).toEqual(["1"]);
  });
  it("detectIndentUnit: tab, 4, 2 and default", () => {
    expect(detectIndentUnit("- a\n\t- b\n")).toBe("\t");
    expect(detectIndentUnit("- a\n    - b\n")).toBe("    ");
    expect(detectIndentUnit("- a\n  - b\n")).toBe("  ");
    expect(detectIndentUnit("no lists\n")).toBe("  ");
    expect(detectIndentUnit("    code block not a list\n")).toBe("  ");
  });
  it("indentMore on a tab-indented doc inserts a tab and touches only that line", () => {
    const doc = "- a\n\t- b\n- c\n";
    let state = EditorState.create({
      doc,
      extensions: [indentUnit.of(detectIndentUnit(doc))],
      selection: { anchor: doc.indexOf("- c") + 3 },
    });
    indentMore({ state, dispatch: (tr) => (state = tr.state) });
    expect(state.doc.toString()).toBe("- a\n\t- b\n\t- c\n");
  });
  it("indentLess removes exactly one tab and leaves other lines byte-identical", () => {
    const doc = "- a\n\t\t- b\n\t- c\n";
    let state = EditorState.create({
      doc,
      extensions: [indentUnit.of("\t")],
      selection: { anchor: doc.indexOf("- b") + 3 },
    });
    indentLess({ state, dispatch: (tr) => (state = tr.state) });
    expect(state.doc.toString()).toBe("- a\n\t- b\n\t- c\n");
  });
  it("buildExtensions configures indentUnit from the opening text", () => {
    const st = EditorState.create({ doc: "- a\n\t- b\n", extensions: buildExtensions("live", { path: "a.md", text: "- a\n\t- b\n" }) });
    expect(st.facet(indentUnit)).toBe("\t");
    const st2 = EditorState.create({ doc: "x", extensions: buildExtensions("live", { path: "a.md", text: "x" }) });
    expect(st2.facet(indentUnit)).toBe("  ");
  });
});

describe("fenced code", () => {
  const code = (v: EditorView) => lineCls(v).filter((x) => x.startsWith("cm-codeblock"));
  const DOCC = "before\n```js\nlet a = 1;\n```\nafter";
  it("styles every line from fence to fence with first/last classes", () => {
    const v = open(DOCC, 0);
    expect(code(v)).toEqual([
      "cm-codeblock cm-codeblock-first cm-codefence@7",
      "cm-codeblock@13",
      "cm-codeblock cm-codeblock-last cm-codefence@24",
    ]);
  });
  it("the cursor inside shows the fences (no cm-codefence)", () => {
    const v = open(DOCC, 16);
    expect(code(v).some((x) => x.includes("cm-codefence"))).toBe(false);
    expect(code(v)).toHaveLength(3);
  });
  it("an unclosed fence decorates to EOF without throwing", () => {
    const v = open("x\n```py\nprint(1)\nmore", 0);
    const c = code(v);
    expect(c).toHaveLength(3);
    expect(c[0]).toContain("cm-codefence");
    expect(c[2]).toContain("cm-codeblock-last");
    expect(c[2]).not.toContain("cm-codefence");
  });
  it("a fence at EOF with nothing after it", () => {
    const v = open("```", 0);
    expect(code(v)).toHaveLength(1);
  });
  it("reading mode keeps fences collapsed even with the cursor inside", () => {
    view = makeView(DOCC, {
      extensions: baseExtensions({ markdownExtensions, extra: [livePreview(), markersAlwaysHidden.of(true)] }),
      selection: { anchor: 16 },
    });
    expect(code(view).filter((x) => x.includes("cm-codefence"))).toHaveLength(2);
  });
  it("all builders leave the document unchanged", () => {
    const doc = "```js\nx\n```\n\n- a\n  - b\n\n> [!tip] t\n\n| a |\n|---|\n| b |\n";
    const v = open(doc, 0);
    expect(v.state.doc.toString()).toBe(doc);
  });
});

describe("keyboard entry into a rendered table", () => {
  const press = (v: EditorView, key: string) => {
    const ev = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
    v.contentDOM.dispatchEvent(ev);
  };
  it("ArrowDown from the line above lands on the table start and reveals it", () => {
    const v = open(DOC, 6);
    expect(blockReplaces(v)).toHaveLength(1);
    press(v, "ArrowDown");
    expect(v.state.selection.main.head).toBe(TSTART);
    expect(blockReplaces(v)).toHaveLength(0);
  });
  it("ArrowUp from the line below lands on the table end", () => {
    const v = open(DOC, TEND + 1);
    press(v, "ArrowUp");
    expect(v.state.selection.main.head).toBe(TEND);
    expect(blockReplaces(v)).toHaveLength(0);
  });
  it("ArrowDown elsewhere does not hijack motion", () => {
    const v = open(DOC, 0);
    press(v, "ArrowDown");
    expect(v.state.selection.main.head).not.toBe(TSTART);
  });
});

describe("callout icon on the first line (fidelity regression)", () => {
  const CALLOUT = "> [!note] T\n> body\n\nEND";
  const icons = (v: EditorView) => v.contentDOM.querySelectorAll(".cm-callout-icon").length;
  const placed = (cursor: number): EditorView => {
    const v = buildView(CALLOUT, cursor);
    return v;
  };
  function buildView(text: string, cursor: number): EditorView {
    view?.destroy();
    view = new EV({
      state: EditorState.create({ doc: text, selection: { anchor: cursor }, extensions: buildExtensions("live", { path: "a.md", text }) }),
      parent: document.body,
    });
    return view;
  }
  it("renders the icon after the caret leaves a title it was touching at position 0", () => {
    const v = placed(0);
    expect(icons(v)).toBe(0);
    selectAt(v, CALLOUT.length);
    expect(icons(v)).toBe(1);
  });
  it("shows the raw [!type] token (brackets included) while the title line is touched", () => {
    const v = placed(0);
    expect(v.state.doc.toString()).toBe(CALLOUT);
    const replaced = decoSnapshot(v).filter((d) => d.kind === "replace" && d.from >= 2 && d.to <= 9);
    expect(replaced).toEqual([]);
  });
  it("never overlaps replace ranges between the icon widget and bracket hiding", () => {
    const v = placed(CALLOUT.length);
    const r = decoSnapshot(v).filter((d) => d.kind === "replace" && d.to > d.from);
    for (let i = 1; i < r.length; i++) expect(r[i].from).toBeGreaterThanOrEqual(r[i - 1].to);
  });
});
