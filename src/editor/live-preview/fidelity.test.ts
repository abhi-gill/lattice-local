// Live Preview fidelity matrix, state layer: every row of e2e/fidelity/matrix.data.ts is driven through a
// REAL EditorView (buildExtensions, the real keymap via runScopeHandlers, a real copy event) in jsdom.
// The WebKit layer (e2e/fidelity.spec.ts) runs the same table with real keyboard/mouse.
import { afterAll, describe, expect, it } from "vitest";
import { EditorView, runScopeHandlers } from "@codemirror/view";
import { makeLongDoc } from "../../../scripts/make-long-doc.mjs";
import { FIDELITY_MATRIX, LONG_DOC, resolvePos, type Expect, type MatrixRow, type Step } from "../../../e2e/fidelity/matrix.data";
import { openBuffer, serialize } from "../buffer";
import { buildExtensions } from "../extensions";
import { decoSnapshot, selectAt, visibleText } from "../testing";

const BOM = "﻿";
const counts = { cases: 0, invariantA: 0, invariantB: 0, invariantC: 0 };

function diskText(row: MatrixRow): string {
  const body = row.eol === "crlf" ? row.doc.replace(/\n/g, "\r\n") : row.doc;
  return (row.bom ? BOM : "") + body;
}

function openRow(row: MatrixRow) {
  const text = diskText(row);
  const note = { text, sha256: "x", eol: row.eol ?? "lf", bom: !!row.bom, finalNewline: false } as const;
  const { state, meta } = openBuffer("Notes/fidelity.md", note, buildExtensions("live", { path: "Notes/fidelity.md", text: row.doc }));
  const view = new EditorView({ state, parent: document.createElement("div") });
  const at = resolvePos(row.doc, row.caret ?? { find: "END" });
  selectAt(view, at);
  return { view, meta, text };
}

function press(view: EditorView, key: string): boolean {
  const ev = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
  return runScopeHandlers(view, ev, "editor");
}

/** Fires a real copy event at the content DOM and returns what the editor put on the clipboard. */
function copyText(view: EditorView): string {
  let out: string | null = null;
  // jsdom has no native selection sync; CM only intercepts copy when its DOM selection is inside the
  // editor, so point the observer's cached DOM selection at the content element (test-only seam).
  const dom = (view as unknown as { observer: { selectionRange: { set(a: Node, ao: number, f: Node, fo: number): void } } }).observer;
  dom.selectionRange.set(view.contentDOM, 0, view.contentDOM, 0);
  const ev = new Event("copy", { bubbles: true, cancelable: true }) as Event & { clipboardData: unknown };
  ev.clipboardData = { clearData() {}, setData: (_t: string, v: string) => (out = v) };
  view.contentDOM.dispatchEvent(ev);
  return out ?? "";
}

const replaceSlices = (view: EditorView) =>
  decoSnapshot(view)
    .filter((d) => d.kind === "replace" && d.to > d.from && !d.widget)
    .map((d) => view.state.sliceDoc(d.from, d.to));

function check(view: EditorView, e: Expect): void {
  if (e.visibleText !== undefined) expect(visibleText(view)).toBe(e.visibleText);
  if (e.hiddenMarkers) {
    const slices = replaceSlices(view);
    for (const m of e.hiddenMarkers) expect(slices, `hidden ${JSON.stringify(m)}`).toContain(m);
  }
  if (e.revealedMarkers) {
    const slices = replaceSlices(view);
    for (const m of e.revealedMarkers) {
      // Some marker strings occur on several lines (e.g. "> "): revealed means fewer hidden than present.
      const present = view.state.doc.toString().split(m).length - 1;
      expect(slices.filter((x) => x === m).length, `revealed ${JSON.stringify(m)}`).toBeLessThan(present);
      expect(visibleText(view), `visible ${JSON.stringify(m)}`).toContain(m); // actually showing
    }
  }
  if (e.docAfter !== undefined) expect(view.state.doc.toString()).toBe(e.docAfter);
  if (e.selectionAfter) {
    const r = view.state.selection.main;
    expect({ from: r.from, to: r.to }).toEqual(e.selectionAfter);
  }
  if (e.widgetKinds) {
    const kinds = decoSnapshot(view).filter((d) => d.widget).map((d) => d.widget);
    expect([...kinds].sort()).toEqual([...e.widgetKinds].sort()); // exact: a touched line must drop its widgets
  }
}

function runStep(view: EditorView, doc: string, step: Step): void {
  switch (step.type) {
    case "none":
      break;
    case "caret":
      selectAt(view, resolvePos(doc, step.at));
      break;
    case "select":
      selectAt(view, resolvePos(doc, step.anchor), resolvePos(doc, step.head));
      break;
    case "key": {
      for (let i = 0; i < (step.times ?? 1); i++) press(view, step.key);
      break;
    }
    case "copy": {
      const sel = view.state.selection.main;
      const got = copyText(view);
      // invariant (c): copy text equals the source slice of the selection.
      expect(got).toBe(view.state.sliceDoc(sel.from, sel.to));
      counts.invariantC++;
      // ...and equals the documented expectation (LF-joined in the table; the clipboard uses the file's EOL).
      if (step.expect.clipboardText !== undefined) expect(got).toBe(step.expect.clipboardText.replace(/\n/g, view.state.lineBreak));
      break;
    }
    case "click":
      break; // WebKit layer only
  }
}

describe("fidelity matrix (state layer)", () => {
  it("has the required breadth with unique ids", () => {
    expect(FIDELITY_MATRIX.length).toBeGreaterThanOrEqual(22);
    expect(new Set(FIDELITY_MATRIX.map((r) => r.id)).size).toBe(FIDELITY_MATRIX.length);
    console.log(`fidelity: ${FIDELITY_MATRIX.length} rows`);
  });

  describe.each(FIDELITY_MATRIX.map((r) => [r.id, r] as const))("%s", (_id, row) => {
    const steps = row.steps.filter((s) => s.layer !== "webkit");

    // Steps are sequential on one view (arrow chains depend on the previous position), so each case
    // replays the row up to its own step: independent cases, no shared mutable state between them.
    it.each(steps.map((s, i) => [i, s.type, s] as const))("step %i (%s)", (i, _t, step) => {
      const { view } = openRow(row);
      try {
        // Replay the prefix up to this step. A "key" step that mutates the doc invalidates later
        // positions, so a row only chains steps across non-editing steps (see data comments); editing
        // steps are always preceded by an explicit caret step.
        let startAt = 0;
        for (let k = i; k >= 0; k--) {
          const st = steps[k];
          if (st.type === "caret" || st.type === "select" || st.type === "none") {
            startAt = k;
            break;
          }
        }
        for (let k = startAt; k <= i; k++) runStep(view, row.doc, steps[k]);
        check(view, step.expect);
        counts.cases++;
      } finally {
        view.destroy();
      }
    });

    it("invariants: no write on caret/selection/copy, decorations never change the doc", () => {
      const { view, meta, text } = openRow(row);
      try {
        for (const step of steps) {
          if (step.type === "key" || step.type === "click") continue;
          runStep(view, row.doc, step);
          decoSnapshot(view); // decorations built for the current selection
          // (b) decorations never change doc
          expect(view.state.doc.toString()).toBe(row.doc);
          counts.invariantB++;
        }
        // (a) serialize after only caret/selection/copy actions equals the original bytes
        expect(serialize(view.state, meta)).toBe(text);
        counts.invariantA++;
      } finally {
        view.destroy();
      }
    });
  });
});

describe("fidelity: long document stays viewport-bounded", () => {
  const doc = makeLongDoc(LONG_DOC.lines);

  it("generates the requested number of lines", () => {
    expect(doc.split("\n")).toHaveLength(LONG_DOC.lines);
  });

  it.each(LONG_DOC.positions.map((p) => [p.id, p.fraction] as const))("inline decorations at %s stay inside the viewport", (_id, fraction) => {
    const { view } = openRow({ id: "long", construct: "long", doc, caret: 0, steps: [] });
    try {
      const at = Math.min(Math.floor(doc.length * fraction), doc.length);
      view.dispatch({ selection: { anchor: at }, scrollIntoView: true });
      const ranges = view.visibleRanges.map((r) => [r.from, r.to] as const);
      const inline = decoSnapshot(view).filter((d) => (d.kind === "mark" || (d.kind === "replace" && !d.widget)) && !d.block);
      const outside = inline.filter((d) => !ranges.some(([a, b]) => d.to >= a && d.from <= b));
      expect(outside).toEqual([]); // T-01-47: inline work is built over visibleRanges only
      expect(inline.length).toBeLessThan(LONG_DOC.maxInlineDecos);
      // Reveal still works at this position (the caret's own construct is handled) and never edits the doc.
      expect(view.state.doc.toString()).toBe(doc);
      // Block decorations come from a whole-document StateField (CM requires it); keep the per-selection
      // rebuild cost bounded. Generous bound: this is a regression tripwire, not a benchmark.
      const t0 = performance.now();
      for (let i = 0; i < 5; i++) view.dispatch({ selection: { anchor: Math.min(at + i * 997, doc.length) } });
      expect((performance.now() - t0) / 5).toBeLessThan(LONG_DOC.maxSelectionMs);
    } finally {
      view.destroy();
    }
  });
});

afterAll(() => {
  console.log(`fidelity: ${counts.cases} matrix cases, invariant(a) x${counts.invariantA}, (b) x${counts.invariantB}, (c) x${counts.invariantC}`);
});
