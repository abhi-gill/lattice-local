// Nested lists: every line inside a ListItem gets its depth (from the syntax tree, never from
// whitespace width, so tab- and space-indented files render the same) for hanging indents.
// Also hosts indent-style detection used to configure indentUnit when a note is opened.
import { Decoration } from "@codemirror/view";
import type { Builder } from "./blocks";

export const buildLists: Builder = (state, tree, out) => {
  const doc = state.doc;
  const depthByLine = new Map<number, number>();
  tree.iterate({
    enter: (ref) => {
      if (ref.name !== "ListItem") return;
      let depth = 0;
      for (let n: typeof ref.node | null = ref.node; n; n = n.parent) if (n.name === "ListItem") depth++;
      const a = doc.lineAt(ref.from).number;
      const b = doc.lineAt(ref.to).number;
      // The deepest item containing a line wins; items nest, so this is a max over containers.
      for (let i = a; i <= b; i++) depthByLine.set(i, Math.max(depthByLine.get(i) ?? 0, depth));
    },
  });
  for (const [num, depth] of depthByLine) {
    out.push(
      Decoration.line({
        class: `cm-list-line cm-list-depth-${depth}`,
        attributes: { style: `--list-depth: ${depth}` },
      }).range(doc.line(num).from),
    );
  }
};

const INDENTED_LIST_LINE = /^([ \t]+)(?:[-*+]|\d+[.)])[ \t]/;

/**
 * The file's own indent style, from its first indented list line: a tab, or 2/4 spaces.
 * Anything else (including no indented list) falls back to two spaces.
 */
export function detectIndentUnit(text: string): string {
  for (const line of text.split(/\r\n|\n|\r/)) {
    const m = INDENTED_LIST_LINE.exec(line);
    if (!m) continue;
    if (m[1].startsWith("\t")) return "\t";
    return m[1].length === 4 ? "    " : "  ";
  }
  return "  ";
}
