// Live Preview fidelity matrix: ONE table (construct x state x action) that drives both test layers:
//   - src/editor/live-preview/fidelity.test.ts  (vitest/jsdom: real EditorView + real keymap)
//   - e2e/fidelity.spec.ts                      (Playwright WebKit: real keyboard + mouse)
//
// Rules the table encodes (the documented Obsidian-parity contract of this editor):
//   R1 reveal: a construct's markers are hidden unless the selection TOUCHES the construct. Touch is
//      inclusive at both ends (reveal.ts), so a caret directly before/after a construct reveals it and a
//      caret one character further out does not. Line-level constructs (headings, quotes) reveal when
//      the caret is anywhere on their line; tables reveal as a whole block.
//   R2 backspace at a boundary: a caret adjacent to a construct touches it, so its markers are already
//      revealed and Backspace removes exactly ONE source character (the marker character). With the
//      caret one character outside, markers are hidden and Backspace removes the outside character.
//   R2b markdown-aware Backspace: with the caret at the start of a list item's or quote's content
//      (directly after "- ", "1. " or "> "), Backspace removes the WHOLE marker (lang-markdown's
//      deleteMarkupBackward), leaving plain text, instead of one character.
//   R3 arrows: the caret steps one source character at a time except across a still-hidden marker,
//      which it crosses as one unit (atomicRanges) and lands touching, which reveals the marker.
//   R4 selection/copy: selections may start/end inside hidden syntax; copy ALWAYS yields the source
//      slice of the selection (markup included).
//   R5 nothing here writes: caret, selection, copy and decoration changes never alter the document, so
//      serialize() of an untouched buffer equals the original bytes (LF, CRLF and BOM variants).
//
// Positions are resolved against the LF-joined document text (EditorState.doc.toString()), identically
// in both layers, so CRLF/BOM variants share one set of expectations.

export type Pos = number | { find: string; off?: number };

export type KeyName = "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" | "Backspace" | "Delete" | "Enter" | "Tab";

export interface Expect {
  /** State layer only: the doc with hidden (replaced) ranges removed. */
  visibleText?: string;
  /** Each string is a replaced (hidden) marker: state = exact replace-range source, WebKit = absent from content text. */
  hiddenMarkers?: string[];
  /** Each string is raw source that must be showing: state = no replace range equals it, WebKit = present in content text. */
  revealedMarkers?: string[];
  docAfter?: string;
  selectionAfter?: { from: number; to: number };
  clipboardText?: string;
  /** State layer only: widget class names present among decorations. */
  widgetKinds?: string[];
  /** WebKit layer only: DOM selector counts. */
  dom?: { selector: string; count: number }[];
}

export type Action =
  | { type: "none" }
  | { type: "caret"; at: Pos }
  | { type: "select"; anchor: Pos; head: Pos }
  | { type: "key"; key: KeyName; times?: number }
  | { type: "click"; target: "construct" | "outside"; selector: string }
  | { type: "copy" };

export type Step = Action & {
  /** Which layer runs the step (default both). Vertical arrows and clicks need real layout. */
  layer?: "state" | "webkit";
  expect: Expect;
};

export interface MatrixRow {
  id: string;
  construct: string;
  /** LF-joined document text. */
  doc: string;
  /** Initial caret (default: at the trailing END line, away from the construct). */
  caret?: Pos;
  eol?: "lf" | "crlf";
  bom?: boolean;
  steps: Step[];
}

export function resolvePos(doc: string, p: Pos): number {
  if (typeof p === "number") return p;
  const i = doc.indexOf(p.find);
  if (i < 0) throw new Error(`fidelity: ${JSON.stringify(p.find)} not in doc`);
  return i + (p.off ?? 0);
}

// ---------------------------------------------------------------------------------------------
// Inline constructs: one builder, identical step set per construct, so the contract is uniform.
// doc is `a SRC c\n\nEND`; SRC starts at 2.
// ---------------------------------------------------------------------------------------------

interface InlineSpec {
  id: string;
  construct: string;
  src: string;
  /** Text the user sees for SRC when markers are hidden. */
  shown: string;
  /** Hidden markers, each unique in the doc and absent from the shown text. */
  markers: string[];
  eol?: "lf" | "crlf";
  bom?: boolean;
}

function inlineRow(s: InlineSpec): MatrixRow {
  const doc = `a ${s.src} c\n\nEND`;
  const start = 2;
  const end = 2 + s.src.length;
  const hiddenVisible = `a ${s.shown} c\n\nEND`;
  const del = (at: number, n = 1) => doc.slice(0, at) + doc.slice(at + n);
  const hide: Expect = { hiddenMarkers: s.markers, visibleText: hiddenVisible };
  const show: Expect = { revealedMarkers: s.markers, visibleText: doc };
  const steps: Step[] = [
    { type: "none", expect: hide },
    { type: "caret", at: start + 1, expect: show },
    { type: "caret", at: start, expect: show },
    { type: "caret", at: end, expect: show },
    { type: "caret", at: start - 1, expect: hide },
    { type: "caret", at: end + 1, expect: hide },
    // Select across the whole construct: markers reveal (selection touches) and copy yields source.
    { type: "select", anchor: 0, head: end + 2, expect: show },
    { type: "copy", expect: { clipboardText: doc.slice(0, end + 2) } },
    // Select starting INSIDE the construct's hidden-marker zone and ending outside.
    { type: "select", anchor: start + 1, head: end + 2, expect: show },
    { type: "copy", expect: { clipboardText: doc.slice(start + 1, end + 2) } },
    // R2: caret adjacent to the closing marker: marker is revealed, Backspace removes one source char.
    { type: "caret", at: end, expect: show },
    { type: "key", key: "Backspace", expect: { docAfter: del(end - 1), selectionAfter: { from: end - 1, to: end - 1 } } },
    // R2: caret one outside the construct removes the OUTSIDE character, not a marker.
    { type: "caret", at: end + 1, expect: {} },
    { type: "key", key: "Backspace", expect: { docAfter: del(end) } },
    // R2: Delete at the opening boundary removes exactly one marker character.
    { type: "caret", at: start, expect: show },
    { type: "key", key: "Delete", expect: { docAfter: del(start), selectionAfter: { from: start, to: start } } },
  ];
  // R3 chain: leftwards across the closing marker, then into it (now revealed).
  const arrows: Step[] = [
    { type: "caret", at: end + 1, expect: hide },
    { type: "key", key: "ArrowLeft", expect: { selectionAfter: { from: end, to: end }, ...show } },
    { type: "key", key: "ArrowLeft", expect: { selectionAfter: { from: end - 1, to: end - 1 } } },
    { type: "caret", at: start - 1, expect: hide },
    { type: "key", key: "ArrowRight", expect: { selectionAfter: { from: start, to: start }, ...show } },
    { type: "key", key: "ArrowRight", expect: { selectionAfter: { from: start + 1, to: start + 1 } } },
  ];
  return {
    id: s.id,
    construct: s.construct,
    doc,
    eol: s.eol,
    bom: s.bom,
    steps: [...steps, ...arrows],
  };
}

// ---------------------------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------------------------

export const FIDELITY_MATRIX: MatrixRow[] = [
  {
    id: "h1",
    construct: "heading level 1",
    doc: "# Title\n\nEND",
    steps: [
      { type: "none", expect: { hiddenMarkers: ["# "], visibleText: "Title\n\nEND", dom: [{ selector: ".cm-h1", count: 1 }] } },
      { type: "caret", at: { find: "Title", off: 3 }, expect: { revealedMarkers: ["# "], visibleText: "# Title\n\nEND", dom: [{ selector: ".cm-h1", count: 1 }] } },
      { type: "caret", at: { find: "Title" }, expect: { revealedMarkers: ["# "] } },
      { type: "caret", at: { find: "END" }, expect: { hiddenMarkers: ["# "] } },
      { type: "caret", at: { find: "Title", off: 5 }, expect: { revealedMarkers: ["# "] } },
      { type: "select", anchor: 0, head: 7, expect: { revealedMarkers: ["# "] } },
      { type: "copy", expect: { clipboardText: "# Title" } },
      // Selection that starts inside the (hidden) marker zone.
      { type: "select", anchor: 1, head: 7, expect: {} },
      { type: "copy", expect: { clipboardText: " Title" } },
      { type: "caret", at: 2, expect: {} },
      { type: "key", key: "Backspace", expect: { docAfter: "#Title\n\nEND", selectionAfter: { from: 1, to: 1 } } },
      { type: "click", target: "construct", selector: ".cm-h1", layer: "webkit", expect: { revealedMarkers: ["# "] } },
      { type: "click", target: "outside", selector: ".cm-line:last-child", layer: "webkit", expect: { hiddenMarkers: ["# "] } },
    ],
  },
  {
    id: "h3",
    construct: "heading level 3",
    doc: "### Three\n\nEND",
    steps: [
      { type: "none", expect: { hiddenMarkers: ["### "], visibleText: "Three\n\nEND", dom: [{ selector: ".cm-h3", count: 1 }] } },
      { type: "caret", at: { find: "Three", off: 2 }, expect: { revealedMarkers: ["### "], visibleText: "### Three\n\nEND" } },
      { type: "caret", at: { find: "END" }, expect: { hiddenMarkers: ["### "] } },
      { type: "select", anchor: 0, head: 9, expect: {} },
      { type: "copy", expect: { clipboardText: "### Three" } },
      { type: "caret", at: 4, expect: { revealedMarkers: ["### "] } },
      { type: "key", key: "Backspace", expect: { docAfter: "###Three\n\nEND" } },
    ],
  },
  inlineRow({ id: "strong", construct: "strong", src: "**b**", shown: "b", markers: ["**"] }),
  inlineRow({ id: "em", construct: "emphasis", src: "*b*", shown: "b", markers: ["*"] }),
  inlineRow({ id: "strike", construct: "strikethrough", src: "~~b~~", shown: "b", markers: ["~~"] }),
  inlineRow({ id: "highlight", construct: "highlight", src: "==b==", shown: "b", markers: ["=="] }),
  inlineRow({ id: "code", construct: "inline code", src: "`b`", shown: "b", markers: ["`"] }),
  inlineRow({ id: "link", construct: "markdown link", src: "[t](http://x.y)", shown: "t", markers: ["[", "](http://x.y)"] }),
  inlineRow({ id: "wikilink", construct: "wikilink", src: "[[Note]]", shown: "Note", markers: ["[[", "]]"] }),
  inlineRow({ id: "wikilink-alias", construct: "wikilink with alias", src: "[[Note|Alias]]", shown: "Alias", markers: ["[[", "Note|", "]]"] }),
  inlineRow({ id: "strong-crlf", construct: "strong (CRLF file)", src: "**b**", shown: "b", markers: ["**"], eol: "crlf" }),
  inlineRow({ id: "strong-bom", construct: "strong (BOM file)", src: "**b**", shown: "b", markers: ["**"], bom: true }),
  {
    id: "embed-chip",
    construct: "embed (link chip, L-08)",
    doc: "a ![[img.png]] c\n\nEND",
    steps: [
      { type: "none", expect: { widgetKinds: ["EmbedChipWidget"], visibleText: "a  c\n\nEND", dom: [{ selector: ".cm-embed-chip", count: 1 }] } },
      { type: "select", anchor: 0, head: 16, expect: {} },
      { type: "copy", expect: { clipboardText: "a ![[img.png]] c" } },
      { type: "select", anchor: 5, head: 16, expect: {} },
      { type: "copy", expect: { clipboardText: "img.png]] c" } },
      { type: "caret", at: 1, expect: { widgetKinds: ["EmbedChipWidget"] } },
      // The chip is one unit: the caret steps onto its boundary, which touches it and reveals the source.
      { type: "key", key: "ArrowRight", expect: { selectionAfter: { from: 2, to: 2 }, revealedMarkers: ["![[img.png]]"] } },
      { type: "caret", at: 14, expect: { revealedMarkers: ["![[img.png]]"] } },
      { type: "caret", at: 15, expect: { widgetKinds: ["EmbedChipWidget"] } },
    ],
  },
  {
    id: "bullet",
    construct: "bullet list",
    doc: "- one\n- two\n\nEND",
    steps: [
      { type: "none", expect: { widgetKinds: ["BulletWidget", "BulletWidget"], visibleText: " one\n two\n\nEND", dom: [{ selector: ".cm-lp-bullet", count: 2 }] } },
      // The touched line shows its raw "-" (its widget drops); the other line keeps its bullet.
      { type: "caret", at: 3, expect: { widgetKinds: ["BulletWidget"], dom: [{ selector: ".cm-lp-bullet", count: 1 }] } },
      { type: "select", anchor: 0, head: 11, expect: {} },
      { type: "copy", expect: { clipboardText: "- one\n- two" } },
      { type: "select", anchor: 1, head: 9, expect: {} },
      { type: "copy", expect: { clipboardText: " one\n- t" } },
      { type: "caret", at: 2, expect: {} },
      { type: "key", key: "Backspace", expect: { docAfter: "one\n- two\n\nEND" } },
      { type: "caret", at: 5, expect: {} },
      { type: "key", key: "Enter", expect: { docAfter: "- one\n- \n- two\n\nEND" } },
    ],
  },
  {
    id: "bullet-crlf",
    construct: "bullet list (CRLF file)",
    doc: "- one\n- two\n\nEND",
    eol: "crlf",
    steps: [
      { type: "none", expect: { widgetKinds: ["BulletWidget", "BulletWidget"] } },
      { type: "select", anchor: 0, head: 11, expect: {} },
      { type: "copy", expect: { clipboardText: "- one\n- two" } },
      { type: "caret", at: 5, expect: {} },
      { type: "key", key: "Enter", expect: { docAfter: "- one\n- \n- two\n\nEND" } },
    ],
  },
  {
    id: "ordered",
    construct: "ordered list",
    doc: "1. one\n2. two\n\nEND",
    steps: [
      { type: "none", expect: { visibleText: "1. one\n2. two\n\nEND", dom: [{ selector: ".cm-list-line", count: 2 }] } },
      { type: "select", anchor: 0, head: 13, expect: {} },
      { type: "copy", expect: { clipboardText: "1. one\n2. two" } },
      { type: "caret", at: 3, expect: {} },
      { type: "key", key: "Backspace", expect: { docAfter: "one\n2. two\n\nEND" } },
    ],
  },
  {
    id: "nested-list",
    construct: "nested tab-indented list",
    doc: "- a\n\t- b\n\t\t- c\n\nEND",
    steps: [
      {
        type: "none",
        expect: {
          widgetKinds: ["BulletWidget", "BulletWidget", "BulletWidget"],
          dom: [
            { selector: ".cm-list-depth-1", count: 1 },
            { selector: ".cm-list-depth-2", count: 1 },
            { selector: ".cm-list-depth-3", count: 1 },
          ],
        },
      },
      { type: "caret", at: { find: "c", off: 1 }, expect: {} },
      { type: "key", key: "Tab", expect: { docAfter: "- a\n\t- b\n\t\t\t- c\n\nEND" } },
      { type: "select", anchor: 0, head: 14, expect: {} },
      { type: "copy", expect: { clipboardText: "- a\n\t- b\n\t\t- c" } },
    ],
  },
  {
    id: "task",
    construct: "task list",
    doc: "- [ ] t\n- [x] d\n\nEND",
    steps: [
      { type: "none", expect: { widgetKinds: ["CheckboxWidget", "CheckboxWidget"], dom: [{ selector: ".cm-task-checkbox", count: 2 }] } },
      // The touched line shows its raw "- [ ]"; the other line keeps its checkbox.
      { type: "caret", at: 6, expect: { widgetKinds: ["CheckboxWidget"], revealedMarkers: ["[ ]"] } },
      { type: "select", anchor: 0, head: 15, expect: {} },
      { type: "copy", expect: { clipboardText: "- [ ] t\n- [x] d" } },
      { type: "select", anchor: 3, head: 15, expect: {} },
      { type: "copy", expect: { clipboardText: " ] t\n- [x] d" } },
      { type: "click", target: "construct", selector: ".cm-line:first-child", layer: "webkit", expect: { dom: [{ selector: ".cm-task-checkbox", count: 1 }], docAfter: "- [ ] t\n- [x] d\n\nEND" } },
    ],
  },
  {
    id: "quote",
    construct: "blockquote",
    doc: "> q\n> r\n\nEND",
    steps: [
      { type: "none", expect: { hiddenMarkers: ["> "], visibleText: "q\nr\n\nEND", dom: [{ selector: ".cm-quote", count: 2 }] } },
      { type: "caret", at: 3, expect: { revealedMarkers: ["> "], visibleText: "> q\nr\n\nEND" } },
      { type: "caret", at: { find: "END" }, expect: { hiddenMarkers: ["> "] } },
      { type: "select", anchor: 0, head: 7, expect: { revealedMarkers: ["> "] } },
      { type: "copy", expect: { clipboardText: "> q\n> r" } },
      { type: "caret", at: 2, expect: { revealedMarkers: ["> "] } },
      { type: "key", key: "Backspace", expect: { docAfter: "q\n> r\n\nEND" } },
    ],
  },
  {
    id: "callout",
    construct: "callout (non-foldable)",
    doc: "> [!note] T\n> body\n\nEND",
    steps: [
      { type: "none", expect: { widgetKinds: ["CalloutIconWidget"], dom: [{ selector: ".cm-callout-icon", count: 1 }, { selector: ".cm-callout-note", count: 2 }] } },
      { type: "select", anchor: 0, head: 18, expect: {} },
      { type: "copy", expect: { clipboardText: "> [!note] T\n> body" } },
      { type: "caret", at: { find: "body", off: 2 }, expect: { dom: [{ selector: ".cm-callout-note", count: 2 }] } },
      { type: "caret", at: { find: "END" }, expect: { dom: [{ selector: ".cm-callout-icon", count: 1 }] } },
      // Regression (found by this matrix): a callout on line 1, caret leaves the title line after having
      // touched it. The icon must come back (overlapping replace ranges used to drop it).
      { type: "caret", at: 0, expect: { widgetKinds: [], dom: [{ selector: ".cm-callout-icon", count: 0 }], revealedMarkers: ["[!note]"] } },
      { type: "caret", at: { find: "END" }, expect: { widgetKinds: ["CalloutIconWidget"], dom: [{ selector: ".cm-callout-icon", count: 1 }] } },
    ],
  },
  {
    id: "fenced-code",
    construct: "fenced code block",
    doc: "```js\nconst a = 1;\n```\n\nEND",
    steps: [
      { type: "none", expect: { visibleText: "```js\nconst a = 1;\n```\n\nEND", dom: [{ selector: ".cm-codeblock", count: 3 }] } },
      { type: "caret", at: { find: "const", off: 3 }, expect: { visibleText: "```js\nconst a = 1;\n```\n\nEND", dom: [{ selector: ".cm-codeblock", count: 3 }] } },
      { type: "select", anchor: 0, head: 22, expect: {} },
      { type: "copy", expect: { clipboardText: "```js\nconst a = 1;\n```" } },
      { type: "select", anchor: { find: "const" }, head: { find: ";" }, expect: {} },
      { type: "copy", expect: { clipboardText: "const a = 1" } },
      { type: "caret", at: { find: "const" }, expect: {} },
      { type: "key", key: "Backspace", expect: { docAfter: "```js\nconst a = 1;\n```\n\nEND".replace("js\nconst", "jsconst") } },
    ],
  },
  {
    id: "hr",
    construct: "horizontal rule",
    doc: "para\n\n---\n\nEND",
    steps: [
      { type: "none", expect: { widgetKinds: ["HrWidget"], dom: [{ selector: ".cm-hr", count: 1 }] } },
      { type: "caret", at: { find: "---", off: 3 }, expect: { revealedMarkers: ["---"], dom: [{ selector: ".cm-hr", count: 0 }] } },
      { type: "caret", at: { find: "END" }, expect: { dom: [{ selector: ".cm-hr", count: 1 }] } },
      { type: "select", anchor: 0, head: 9, expect: {} },
      { type: "copy", expect: { clipboardText: "para\n\n---" } },
      { type: "caret", at: { find: "---", off: 3 }, expect: {} },
      { type: "key", key: "Backspace", expect: { docAfter: "para\n\n--\n\nEND" } },
    ],
  },
  {
    id: "table",
    construct: "table (render + reveal, not in-cell)",
    doc: "| a | b |\n|---|---|\n| 1 | 2 |\n\nEND",
    steps: [
      { type: "none", expect: { widgetKinds: ["TableWidget"], dom: [{ selector: ".cm-table-widget table", count: 1 }, { selector: ".cm-table-source", count: 0 }] } },
      { type: "caret", at: 3, expect: { dom: [{ selector: ".cm-table-widget table", count: 0 }, { selector: ".cm-table-source", count: 3 }], visibleText: "| a | b |\n|---|---|\n| 1 | 2 |\n\nEND" } },
      { type: "caret", at: 0, expect: { dom: [{ selector: ".cm-table-source", count: 3 }] } },
      { type: "caret", at: { find: "2 |", off: 3 }, expect: { dom: [{ selector: ".cm-table-source", count: 3 }] } },
      { type: "caret", at: { find: "END" }, expect: { dom: [{ selector: ".cm-table-widget table", count: 1 }] } },
      { type: "select", anchor: 0, head: 29, expect: {} },
      { type: "copy", expect: { clipboardText: "| a | b |\n|---|---|\n| 1 | 2 |" } },
      { type: "caret", at: { find: "END" }, expect: {} },
      { type: "key", key: "ArrowUp", layer: "webkit", expect: { dom: [{ selector: ".cm-table-widget table", count: 1 }] } },
      { type: "key", key: "ArrowUp", layer: "webkit", expect: { dom: [{ selector: ".cm-table-widget table", count: 0 }, { selector: ".cm-table-source", count: 3 }] } },
      { type: "key", key: "ArrowDown", times: 3, layer: "webkit", expect: { dom: [{ selector: ".cm-table-widget table", count: 1 }] } },
      { type: "click", target: "construct", selector: ".cm-table-widget", layer: "webkit", expect: { dom: [{ selector: ".cm-table-source", count: 3 }] } },
    ],
  },
  {
    id: "frontmatter-heading",
    construct: "heading directly after frontmatter",
    doc: "---\ntitle: x\n---\n# H\n\nEND",
    steps: [
      { type: "none", expect: { hiddenMarkers: ["# "], visibleText: "---\ntitle: x\n---\nH\n\nEND" } },
      { type: "caret", at: { find: "title", off: 3 }, expect: { hiddenMarkers: ["# "] } },
      { type: "caret", at: { find: "# H", off: 3 }, expect: { revealedMarkers: ["# "] } },
      { type: "caret", at: { find: "# H" }, expect: { revealedMarkers: ["# "] } },
      { type: "key", key: "Backspace", expect: { docAfter: "---\ntitle: x\n---# H\n\nEND" } },
      { type: "select", anchor: 0, head: { find: "H", off: 1 }, expect: {} },
      { type: "copy", expect: { clipboardText: "---\ntitle: x\n---\n# H" } },
    ],
  },
];

// ---------------------------------------------------------------------------------------------
// Long document: decoration work must stay viewport-bounded at top / middle / bottom.
// ---------------------------------------------------------------------------------------------

export const LONG_DOC = {
  lines: 10000,
  positions: [
    { id: "top", fraction: 0 },
    { id: "middle", fraction: 0.5 },
    { id: "bottom", fraction: 1 },
  ],
  /** Max rendered .cm-line elements in WebKit at any scroll position (virtualization). */
  maxDomLines: 400,
  /** State layer: inline (mark/replace) decorations at any position, all inside the viewport. */
  maxInlineDecos: 1000,
  /** State layer tripwire: mean ms per selection change on the 10,000-line doc (block field is whole-document). */
  maxSelectionMs: 250,
} as const;
