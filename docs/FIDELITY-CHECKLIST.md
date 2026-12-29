# Live Preview fidelity checklist

Gate for Phase 1 success criterion 2 (EDIT-01, EDIT-04): the editor must behave correctly at the awkward edges.

## Automated: `pnpm test:fidelity`

One table, `e2e/fidelity/matrix.data.ts` (`FIDELITY_MATRIX`, `LONG_DOC`), drives two layers:

| Layer | File | Runs in | What it uses |
|-------|------|---------|--------------|
| State | `src/editor/live-preview/fidelity.test.ts` | vitest / jsdom | real `EditorView`, `buildExtensions("live")`, the real keymap via `runScopeHandlers`, a real `copy` event |
| WebKit | `e2e/fidelity.spec.ts` | Playwright WebKit | real keyboard and mouse against the harness app; `window.__cm` (harness only) to place the caret |

Constructs covered: H1, H3, strong, emphasis, strikethrough, highlight, inline code, markdown link, wikilink,
wikilink with alias, embed chip, bullet, ordered, nested tab-indented list, task, blockquote, callout, fenced
code, horizontal rule, table, heading right after frontmatter, plus CRLF and BOM variants of strong and bullet.

Actions per construct: caret inside / at both boundaries / one outside (inclusive-touch reveal), select across
hidden syntax then copy (source yields), Backspace and Delete at a boundary, Arrow over a hidden marker or
widget, click into and out of a rendered construct, and (WebKit) a 10,000-line document scrolled to
top / middle / bottom (fewer than 400 `.cm-line` nodes, correct top line, no page errors, no file write).

Invariants asserted on every row: (a) caret/selection/copy never change what `serialize()` returns (LF, CRLF,
BOM), (b) decorations never change the document, (c) copied text equals the source slice of the selection.

The contract the table encodes (R1-R5) is written at the top of `matrix.data.ts`.

## Manual side-by-side against Obsidian

Open `fixtures/` sample note (or any note with the items below) in Lattice and in Obsidian Live Preview.
Mark each box pass/fail; any fail goes to `docs/BACKLOG.md` with a screenshot.

- [ ] Headings H1-H6: marker hidden off-line, shown on the line, size ladder matches
- [ ] Bold / italic / strike / highlight / inline code: markers reveal only when the caret touches the span
- [ ] Table: renders as a grid; caret entering (arrow or click) reveals the pipe source; leaving re-renders
- [ ] Callout (`> [!note] Title`): icon, title, tinted body; raw `[!note]` shows while the title line is touched
- [ ] Nested list (tab-indented, 3 levels): bullets, indentation, Tab/Shift-Tab behave
- [ ] Task list: checkbox renders, click toggles, `- [ ]` shows on the touched line
- [ ] Markdown link: text shown, URL hidden; caret in it shows `[text](url)`
- [ ] Wikilink and `[[Target|Alias]]`: alias shown, brackets hidden; click follows; unresolved styled
- [ ] Fenced code: monospace block, language tag, no marker hiding
- [ ] Select across a link or bold span and copy: pasted text is the raw Markdown
- [ ] Backspace right after a bold/link span: removes one marker character, not the whole span
- [ ] Scroll a very long note top to bottom: no jumps, caret stays in view, no blank gaps

## Known deviations

Scoped gaps in Phase 1. They are deliberate and listed here so they are not mistaken for regressions.

1. **Foldable callouts (`[!note]-` / `[!note]+`) render expanded.** The chevron is shown but is not interactive;
   hiding body lines needs height-map-safe folding.
2. **Tables render and reveal, they are not editable in place.** The caret entering the table (arrow, click)
   shows the pipe source for the whole table (A6); there is no in-cell editing.
3. **Embeds and images are link chips (L-08).** `![[x]]` / `![](x)` render as a labelled chip, not inline content.
4. **Mermaid diagrams use one fixed neutral theme.** They do not follow the app/light/dark theme.
5. **Deep lists use a simple hanging indent.** Visual indent per level is a fixed step; wrapped lines inside
   deeply nested items do not realign exactly like Obsidian.
6. **Reading view is read-only Live Preview (A1).** Same renderer with markers always hidden and the document locked.
7. **Undo history is per view in split panes.** Two panes on one file share the text but not the undo stack.

## Performance characteristics worth knowing

- Inline decorations (emphasis, links, wikilinks, hidden markers) are built over the visible ranges only.
- Block decorations (tables, callouts, lists, code) come from a whole-document `StateField` because CodeMirror
  requires block widgets to be provided that way. On a 10,000-line document that is ~4,500 decorations rebuilt
  on every selection change, about 20 ms in jsdom; the fidelity tests keep a generous tripwire on it.
  Incremental or viewport-scoped rebuilding is a future optimisation, not a Phase 1 gap.

## Defects the matrix found and fixed in Phase 1

- Callout icon vanished when a callout on line 1 had been touched at position 0 and the caret then left
  (overlapping replace ranges from the inline plugin and the callout builder). The callout token is now owned
  by one source; the raw `[!type]` also shows correctly while the title line is touched.
- A long note could not scroll: the editor mount grew to the document height and the pane clipped it.
  `.lattice-editor-mount` now fills the remaining height and may shrink.
