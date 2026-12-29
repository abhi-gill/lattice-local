// NAV-09: headings of a note computed live from the editor's Lezer syntax tree (not the MetadataCache).
import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import type { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { getActiveEditor, onActiveEditorChange, onActiveEditorUpdate } from "../../app/active-editor";

export interface OutlineItem {
  level: number;
  text: string;
  /** Document offset of the heading start. */
  from: number;
  /** One-based line number of the heading start. */
  line: number;
}

const HEADING = /^(?:ATXHeading|SetextHeading)([1-6])$/;

/** Heading text without markdown marks: `#`s, emphasis, code ticks, highlight, links keep display text. */
export function cleanHeadingText(raw: string): string {
  return raw
    .replace(/\[\[([^\]|]*)\|([^\]]*)\]\]/g, "$2")
    .replace(/\[\[([^\]]*)\]\]/g, "$1")
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/(\*\*|__|~~|==)/g, "")
    .replace(/`+/g, "")
    .replace(/(^|[\s(])[*_]+|[*_]+(?=$|[\s).,;:!?])/g, "$1")
    .replace(/\s+/g, " ")
    .trim();
}

export function outlineFromState(state: EditorState): OutlineItem[] {
  const tree = ensureSyntaxTree(state, state.doc.length, 50) ?? syntaxTree(state);
  const out: OutlineItem[] = [];
  tree.iterate({
    enter(node) {
      const m = HEADING.exec(node.name);
      if (!m) return;
      const level = Number(m[1]);
      const doc = state.doc;
      let raw: string;
      if (node.name.startsWith("ATX")) {
        raw = doc
          .sliceString(node.from, node.to)
          .replace(/^#{1,6}[ \t]*/, "")
          .replace(/[ \t]+#+[ \t]*$/, "")
          .replace(/^#+[ \t]*$/, "");
      } else {
        // Setext: every line but the underline is content.
        const first = doc.lineAt(node.from).number;
        const last = doc.lineAt(node.to).number;
        const lines: string[] = [];
        for (let n = first; n < last; n++) lines.push(doc.line(n).text);
        raw = lines.join(" ");
      }
      out.push({ level, text: cleanHeadingText(raw), from: node.from, line: doc.lineAt(node.from).number });
      return false;
    },
  });
  return out;
}

/** Scroll to and place the cursor at the heading start. */
export function jumpToHeading(view: EditorView, item: OutlineItem): void {
  const pos = Math.min(item.from, view.state.doc.length);
  view.dispatch({ selection: { anchor: pos }, effects: EditorView.scrollIntoView(pos, { y: "start" }) });
  view.focus();
}

export interface OutlineSnapshot {
  view: EditorView | null;
  items: OutlineItem[];
}

/** Live outline of the active editor: recomputed `delay` ms after doc changes and on editor switch. */
export function createOutlineTracker(onChange: (s: OutlineSnapshot) => void, delay = 100): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const emit = () => {
    const view = getActiveEditor();
    onChange({ view, items: view ? outlineFromState(view.state) : [] });
  };
  const offChange = onActiveEditorChange(() => {
    clearTimeout(timer);
    emit();
  });
  let lastDoc: unknown;
  const offUpdate = onActiveEditorUpdate((view) => {
    if (!view || view.state.doc === lastDoc) return; // selection-only change
    lastDoc = view.state.doc;
    clearTimeout(timer);
    timer = setTimeout(emit, delay);
  });
  lastDoc = getActiveEditor()?.state.doc;
  emit();
  return () => {
    clearTimeout(timer);
    offChange();
    offUpdate();
  };
}
