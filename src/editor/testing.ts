// TEST-ONLY helpers. Never import this module from production code or .svelte components.
import { EditorState, type Extension } from "@codemirror/state";
import { Decoration, EditorView, type DecorationSet } from "@codemirror/view";

export interface StateOpts {
  extensions?: Extension[];
  selection?: { anchor: number; head?: number };
  eol?: "lf" | "crlf";
}

export interface DecoEntry {
  from: number;
  to: number;
  kind: "mark" | "replace" | "line" | "widget";
  cls?: string;
  block?: boolean;
  widget?: string;
}

export function makeState(text: string, opts: StateOpts = {}): EditorState {
  const extensions: Extension[] = [...(opts.extensions ?? [])];
  if (opts.eol === "crlf") extensions.push(EditorState.lineSeparator.of("\r\n"));
  return EditorState.create({
    doc: text,
    extensions,
    selection: opts.selection ? { anchor: opts.selection.anchor, head: opts.selection.head ?? opts.selection.anchor } : undefined,
  });
}

/** EditorView attached to a detached div (jsdom). Call view.destroy() when done. */
export function makeView(text: string, opts: StateOpts = {}): EditorView {
  return new EditorView({ state: makeState(text, opts), parent: document.createElement("div") });
}

interface PointLike {
  point?: boolean;
  isReplace?: boolean;
  block?: boolean;
  spec: { class?: string; widget?: { constructor: { name: string } } };
}

function classify(deco: Decoration): DecoEntry["kind"] {
  const d = deco as unknown as PointLike;
  if (!d.point) return "mark";
  if (d.isReplace) return "replace";
  return d.spec.widget ? "widget" : "line";
}

/** Sorted, serializable snapshot of every decoration in the editor's decorations facet. */
export function decoSnapshot(viewOrState: EditorView | EditorState): DecoEntry[] {
  const view = viewOrState instanceof EditorView ? viewOrState : null;
  const state = view ? view.state : (viewOrState as EditorState);
  const out: DecoEntry[] = [];
  for (const source of state.facet(EditorView.decorations)) {
    let set: DecorationSet;
    if (typeof source === "function") {
      if (!view) continue; // function providers need a view
      set = source(view);
    } else set = source;
    set.between(0, state.doc.length, (from, to, value) => {
      const kind = classify(value);
      const e: DecoEntry = { from, to, kind };
      const spec = value.spec as { class?: string; widget?: { constructor: { name: string } } };
      if (spec.class) e.cls = spec.class;
      if ((value as unknown as PointLike).block) e.block = true;
      if (spec.widget) e.widget = spec.widget.constructor.name;
      out.push(e);
    });
  }
  return out.sort((a, b) => a.from - b.from || a.to - b.to || a.kind.localeCompare(b.kind));
}

/** Document text with replaced (hidden) ranges removed: what the user sees. */
export function visibleText(view: EditorView): string {
  const doc = view.state.doc.toString();
  const hidden = decoSnapshot(view)
    .filter((d) => d.kind === "replace" && d.to > d.from)
    .sort((a, b) => a.from - b.from);
  let out = "";
  let pos = 0;
  for (const h of hidden) {
    if (h.from > pos) out += doc.slice(pos, h.from);
    pos = Math.max(pos, h.to);
  }
  return out + doc.slice(pos);
}

export function selectAt(view: EditorView, anchor: number, head?: number): void {
  view.dispatch({ selection: { anchor, head: head ?? anchor } });
}
