// Fenced code: every line from the opening to the closing fence is a real, styled line. Fence
// lines are collapsed visually by CSS (class cm-codefence) unless the selection touches the block.
import { Decoration } from "@codemirror/view";
import type { Builder } from "./blocks";
import { mermaidBlock } from "./mermaid";
import { isRevealed } from "./reveal";

export const buildCode: Builder = (state, tree, out) => {
  const doc = state.doc;
  tree.iterate({
    enter: (ref) => {
      if (ref.name !== "FencedCode") return;
      // A rendered diagram replaces its lines; no line decorations underneath it.
      const mer = mermaidBlock(state, ref.node);
      if (mer && !isRevealed(state, mer.from, mer.to)) return false;
      const first = doc.lineAt(ref.from);
      const last = doc.lineAt(Math.max(ref.from, ref.to));
      const marks = ref.node.getChildren("CodeMark");
      // Closed only when a second CodeMark exists on a later line than the opener.
      const closing = marks.length >= 2 && doc.lineAt(marks[marks.length - 1].from).number > first.number;
      const showFences = isRevealed(state, ref.from, ref.to);
      for (let n = first.number; n <= last.number; n++) {
        const l = doc.line(n);
        let cls = "cm-codeblock";
        if (n === first.number) cls += " cm-codeblock-first";
        if (n === last.number) cls += " cm-codeblock-last";
        const isFence = n === first.number || (closing && n === last.number);
        if (isFence && !showFences) cls += " cm-codefence";
        out.push(Decoration.line({ class: cls }).range(l.from));
      }
      return false;
    },
  });
};
