# Lattice — Backlog & Captured Notes

Running capture of owner feedback and deferred items. Dated 2026-10-25.

## North star (owner, 2026-10-25)

Lattice should become **the control center for running the brain** — a usable app that is **aware of
the jobs, the system, and the work used by the board** (the `_System/` PM boards + nightly jobs in
the agent workspace), on top of being an Obsidian-grade vault editor. This maps to:
- **Phase 4 — Multiple brains / MCP**: run and switch between brains, search/recall/remember.
- **Phase 6 — Agent-workspace dashboards**: read-only views over `_System/pm` boards, nightly job
  runs (M365/meetings/GitHub/ADO), and Review/Runs logs — the "control center" surface.

Treat these two phases as the priority payoff once Phase 1 (editor/navigation/rendering) is solid.

## Deferred bugs

- **[FIXED, plan 01-26] sidebar scroll artifact** (observed in M1). Root cause: `.lattice-editor-mount`
  had no sizing, so a tall note grew to full document height (~195,000px for 10k lines) and the pane
  clipped it instead of scrolling. Fixed in `editor.css`; a WebKit fidelity test now asserts the
  scroller has room and actually moves at top/middle/bottom of a 10,000-line note.

## Remaining polish (post Phase 1)

- **Mermaid dark-mode theming** — theme is currently fixed to `neutral`; wire it to the app theme.
- **Deep-list hanging indent** — source indent whitespace stays visible so very deep lists look
  double-indented. Cosmetic.
- **Flaky e2e** — `usable-loop` "last vault reopened on launch" flaked once under the full parallel
  Playwright run (passed on rerun / in isolation). Likely a reload-timing race in the harness; add a
  wait-for-ready before asserting. *Priority: low.*
- Obsidian side-by-side visual check (owner) — see `docs/PHASE1-GATE.md`.

## Rendering requests (owner wants "render like Obsidian")

- **Live Preview rendering** (headings/emphasis/lists/quotes/code/links inline) — Phase 1 plans
  01-13 (inline) + 01-16 (blocks) + 01-17 (reading view). Currently the editor is source-mode only.
- **Markdown reading preview** — a toggleable rendered reading view (Phase 1 plan 01-17).
- **Mermaid diagram support** — render ```mermaid fenced blocks as diagrams in reading view / Live
  Preview. NEW (not in the original plan). Add the `mermaid` package (gated through the package
  checkpoint), render in a sandboxed container (no network, textContent/DOM-safe), with a code
  fallback on parse error. Fold into the block-render plan (01-16) or a dedicated follow-up plan.
- (Later) embeds/images transclusion — currently link chips (scoped A-items).

## Status at capture

Phase 0 complete (unsigned pipeline). Phase 1 at M1 (plans 01-01..01-09): usable vault editor
(open/tree/tabs/edit/autosave). Remaining Phase 1: 01-10..01-27 (metadata cache, Live Preview,
nav panels, search, history, fidelity). Then Phase 4 + Phase 6 for the control center.

## Post-pivot test baseline

- **JobsView clock-brittleness fix** — `src/agent/JobsView.test.ts` was computing a nightly job as
  `overdue` once wall-clock time drifted past the frozen fixture dates (fixtures ~2026-10-25, run at
  2026-11-03 → a 9-day-old "nightly" read as overdue). The runtime was correct; only the test was
  brittle because `jobsSource.load` used the real `new Date()` clock. Fixed by adding an injectable
  `now` seam to `jobsSource.load` (default `new Date()`, mirroring `runLintState`'s content-stale
  clock) and freezing it in the test, so `ok` vs `overdue` is deterministic at any wall-clock time.
- **Shelved-phase test suites** — the standalone-Obsidian-rebuild suites (plugin-host / editor /
  sync-core / sync-crypto, etc.) are shelved per `docs/RESCOPE.md` and are **no longer part of the
  companion**, yet they still run under `pnpm test:unit` and include a known `real-git.test.ts`
  teardown flake. A future cleanup could scope `pnpm test:unit` to the companion (brains + agent
  dashboards + app shell) and move the shelved suites behind a separate script. **Not done now —
  recorded only.**
