// Callouts: `> [!type] Title` blockquotes. Every line of the quote gets line classes; the
// `[!type]` token is replaced by an icon widget while the first line is untouched. Body text stays
// plain editable text. Foldable callouts (`[!note]-` / `+`) render expanded with a non-interactive
// chevron in Phase 1 (known scoped gap: hiding body lines needs height-map-safe folding).
import { syntaxTree } from "@codemirror/language";
import type { EditorState } from "@codemirror/state";
import type { SyntaxNode } from "@lezer/common";
import { Decoration } from "@codemirror/view";
import { WidgetType } from "@codemirror/view";
import type { Builder } from "./blocks";
import { isRevealed } from "./reveal";

export const CALLOUT_TYPES = [
  "note", "info", "tip", "success", "question", "warning", "failure", "danger", "bug", "example", "quote", "abstract", "todo",
] as const;

/** Obsidian aliases mapped to their canonical styling type. */
const ALIASES: Record<string, string> = {
  summary: "abstract", tldr: "abstract", hint: "tip", important: "tip", check: "success", done: "success",
  help: "question", faq: "question", caution: "warning", attention: "warning", fail: "failure", missing: "failure",
  error: "danger", cite: "quote",
};

export function calloutKind(type: string): string {
  const t = type.toLowerCase();
  const k = ALIASES[t] ?? t;
  return (CALLOUT_TYPES as readonly string[]).includes(k) ? k : "note";
}

const ICONS: Record<string, string> = {
  note: "✎", info: "ℹ", tip: "★", success: "✔", question: "?", warning: "⚠", failure: "✖", danger: "⚡",
  bug: "✱", example: "☰", quote: "❝", abstract: "≡", todo: "☐",
};

const CALLOUT_RE = /^>\s*\[!([\w-]+)\]([+-]?)\s*(.*)$/;

/**
 * True when the Link node starting at `linkFrom` is the `[!type]` token of a callout's title line. While the
 * callout widget is shown it replaces that whole token, so the inline plugin must not also hide the link's
 * brackets: two overlapping replace ranges from different sources render in an unspecified order and the
 * icon widget could vanish (fidelity matrix: callout on line 1 after the caret leaves it).
 */
export function isCalloutToken(state: EditorState, linkFrom: number): boolean {
  const line = state.doc.lineAt(linkFrom);
  const m = CALLOUT_RE.exec(line.text);
  if (!m || line.from + m[0].indexOf("[") !== linkFrom) return false;
  for (let n: SyntaxNode | null = syntaxTree(state).resolveInner(linkFrom, 1); n; n = n.parent) {
    if (n.name === "Blockquote") return n.from === line.from;
  }
  return false;
}

export const capitalize = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

export class CalloutIconWidget extends WidgetType {
  constructor(
    readonly kind: string,
    readonly title: string,
    readonly fold: string,
  ) {
    super();
  }
  eq(other: WidgetType): boolean {
    return other instanceof CalloutIconWidget && other.kind === this.kind && other.title === this.title && other.fold === this.fold;
  }
  toDOM(): HTMLElement {
    const wrap = document.createElement("span");
    wrap.className = "cm-callout-head";
    const icon = document.createElement("span");
    icon.className = "cm-callout-icon";
    icon.textContent = ICONS[this.kind] ?? ICONS.note;
    wrap.appendChild(icon);
    if (this.title) {
      const t = document.createElement("span");
      t.className = "cm-callout-title-text";
      t.textContent = this.title;
      wrap.appendChild(t);
    }
    if (this.fold) {
      const c = document.createElement("span");
      c.className = "cm-callout-chevron";
      c.textContent = this.fold === "-" ? "▸" : "▾";
      wrap.appendChild(c);
    }
    return wrap;
  }
  ignoreEvent(): boolean {
    return false;
  }
}

export const buildCallouts: Builder = (state, tree, out, atomic) => {
  const doc = state.doc;
  tree.iterate({
    enter: (ref) => {
      if (ref.name !== "Blockquote") return;
      const firstLine = doc.lineAt(ref.from);
      const m = CALLOUT_RE.exec(doc.sliceString(ref.from, firstLine.to));
      if (!m) return;
      const kind = calloutKind(m[1]);
      const lastLine = doc.lineAt(ref.to);
      for (let n = firstLine.number; n <= lastLine.number; n++) {
        const l = doc.line(n);
        const cls = "cm-callout cm-callout-" + kind + (n === firstLine.number ? " cm-callout-title" : "");
        out.push(Decoration.line({ class: cls }).range(l.from));
      }
      if (!isRevealed(state, firstLine.from, firstLine.to)) {
        const tokenFrom = ref.from + m[0].indexOf("[");
        const tokenTo = tokenFrom + 2 + m[1].length + 1 + m[2].length;
        const title = m[3].trim() === "" ? capitalize(m[1]) : "";
        const deco = Decoration.replace({ widget: new CalloutIconWidget(kind, title, m[2]) }).range(tokenFrom, tokenTo);
        out.push(deco);
        atomic.push(deco);
      }
      // Nested quotes inside a callout are part of its body; do not descend into them.
      return false;
    },
  });
};
