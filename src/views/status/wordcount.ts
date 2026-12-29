// NAV-10: live word and character counts for the active note (selection-aware, frontmatter excluded).
import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import type { EditorState } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { getActiveEditor, onActiveEditorChange, onActiveEditorUpdate } from "../../app/active-editor";

interface SegmenterLike {
  segment(s: string): Iterable<{ isWordLike?: boolean }>;
}
type SegmenterCtor = new (locale?: string, opts?: { granularity: "word" }) => SegmenterLike;

let cached: { ctor: SegmenterCtor; seg: SegmenterLike } | null = null;

function segmenter(): SegmenterLike | null {
  const ctor = (Intl as unknown as { Segmenter?: SegmenterCtor }).Segmenter;
  if (!ctor) return null;
  if (cached?.ctor !== ctor) cached = { ctor, seg: new ctor(undefined, { granularity: "word" }) };
  return cached.seg;
}

/** Word count via Intl.Segmenter (CJK-aware); whitespace split fallback when unavailable. */
export function countWords(text: string): number {
  const seg = segmenter();
  if (!seg) return text.split(/\s+/).filter((w) => w.length > 0).length;
  let n = 0;
  for (const s of seg.segment(text)) if (s.isWordLike) n++;
  return n;
}

export interface TextStats {
  words: number;
  characters: number;
  selection: boolean;
}

/** End offset of the leading frontmatter block, or 0. */
export function frontmatterEnd(state: EditorState): number {
  const tree = ensureSyntaxTree(state, state.doc.length, 50) ?? syntaxTree(state);
  let end = 0;
  tree.iterate({
    enter(node) {
      if (node.name === "Frontmatter") {
        end = node.to;
        return false;
      }
      return node.name === "Document" ? undefined : false;
    },
  });
  return end;
}

export function statsForState(state: EditorState): TextStats {
  const fmEnd = frontmatterEnd(state);
  const doc = state.doc;
  const ranges = state.selection.ranges.filter((r) => !r.empty);
  let text: string;
  let selection = false;
  if (ranges.length > 0) {
    const parts = ranges
      .map((r) => ({ from: Math.max(r.from, fmEnd), to: r.to }))
      .filter((r) => r.to > r.from)
      .map((r) => doc.sliceString(r.from, r.to));
    if (parts.length > 0) {
      text = parts.join("\n");
      selection = true;
    } else text = doc.sliceString(fmEnd);
  } else text = doc.sliceString(fmEnd);
  return { words: countWords(text), characters: [...text.replace(/\r?\n/g, "")].length, selection };
}

export function formatStats(s: TextStats): string {
  const w = `${s.words} ${s.words === 1 ? "word" : "words"}`;
  const c = `${s.characters} ${s.characters === 1 ? "character" : "characters"}`;
  return `${w}, ${c}${s.selection ? " (selection)" : ""}`;
}

/** Stats of the active editor, recomputed `delay` ms after doc/selection changes; `null` without an editor. */
export function createStatusTracker(onChange: (s: TextStats | null, view: EditorView | null) => void, delay = 150): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const emit = () => {
    const view = getActiveEditor();
    onChange(view ? statsForState(view.state) : null, view);
  };
  const offChange = onActiveEditorChange(() => {
    clearTimeout(timer);
    emit();
  });
  const offUpdate = onActiveEditorUpdate(() => {
    clearTimeout(timer);
    timer = setTimeout(emit, delay);
  });
  emit();
  return () => {
    clearTimeout(timer);
    offChange();
    offUpdate();
  };
}
