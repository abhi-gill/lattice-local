# Phase 1 exit gate

One command proves the machine-checkable part of the Phase 1 MVP exit:

```
pnpm verify:phase1        # = bash scripts/verify-phase1.sh
pnpm test:realvault       # real-vault editor byte stability only
```

The script prepares the pinned, tracked-files-only clone of the real vault
(`scripts/prepare-fixture-vault.sh`, `fixtures/FIXTURE_VAULT_REF`), exports `LATTICE_FIXTURE_VAULT`, runs eight
steps in order and prints a PASS/FAIL row for each. The clone is removed on exit. The source vault is never
written and its `.env` is never read; tests log counts and offsets only, never note names or text.

| # | Step | Proves |
|---|------|--------|
| 1 | `cargo test --workspace` | Rust crates (vault-fs, vault-index, vault-search, vault-history, app commands) |
| 2 | `vault-fs --test byte_stability` | Rust read/write path is byte-stable on the real vault |
| 3 | `vault-index --test real_vault` + `vault-search ... within_budget` | index scan / 5,000-note scale / search budgets, vault untouched |
| 4 | `pnpm test` | vitest units, eslint, capability boundary audit |
| 5 | `pnpm run audit:bundle` | bundle audit |
| 6 | `pnpm test:fidelity` | Live Preview fidelity matrix (state + WebKit) |
| 7 | `playwright test` | every e2e spec incl. `e2e/bytes-and-perf.spec.ts` (no-write sweep, edit locality, budgets) |
| 8 | `vitest run src/editor/realvault` | every real-vault note opens in the full editor stack and serializes to identical bytes; property set/add/delete idempotence; 1-character edit locality; no-write sweep (size+mtime of every file); lossy-serializer negative control |

## Manual side-by-side

Not automatable; do once on the owner's real vault before switching over.

- [ ] Open 5 representative notes (frontmatter-heavy, callouts, tables, tasks, wikilink-dense) in Lattice and in Obsidian Live Preview; compare rendering (see also `docs/FIDELITY-CHECKLIST.md`).
- [ ] Compare the Unresolved, Tags and Backlinks panes with Obsidian's counts for the dogfood list. The reference counts printed by `cargo test -p vault-index --test real_vault -- --nocapture` (`real vault: notes=... links=... resolved=... unresolved=... tags=...`) are the numbers to compare.
- [ ] Compare the status-bar word count on 3 notes against Obsidian.
- [ ] Confirm the bookmarks private store (app data dir, never the vault) is acceptable.

## Budgets

Constants at the top of the file; failing a budget fails the gate. Tune per CI machine, never to hide a regression.

| Budget | Where | Value | Measured (dev Mac, WebKit) |
|--------|-------|-------|----------------------------|
| 10,000-line note open to first line | `e2e/bytes-and-perf.spec.ts` `OPEN_10K_MS` | 2000 ms | ~150 ms |
| Keystroke p95 (keydown to next frame, 100 keys) | `P95_KEYSTROKE_MS` | 50 ms | ~21-24 ms |
| Scroll end to end, longest frame gap | `SCROLL_FRAME_MS * 4` | 200 ms | ~50-70 ms |
| 5,000-note tree first paint, DOM rows | `TREE_5K_MS`, rows < 100 | 1500 ms | ~80-150 ms, 35 rows |
| Index scan, real vault | `vault-index/tests/real_vault.rs` `SCAN_BUDGET_MS` | 2000 ms | ~25 ms |
| Index scan, 5,000 notes / incremental upsert | `SCALE_BUDGET_MS`, `UPSERT_BUDGET_MS` | 5000 / 50 ms | ~205 / 0 ms |
| Search, 5,000 notes / real vault | `vault-search/tests/search.rs` | 3000 / 500 ms | ~140 / ~11 ms |

Note: the browser harness's mock index resolves links quadratically (test-only), so the 5,000-note tree budget
uses link-free bodies; the real index is Rust and is budgeted separately above.

## Known deviations

Copied from `docs/FIDELITY-CHECKLIST.md`.

1. Foldable callouts (`[!note]-` / `[!note]+`) render expanded; the chevron is not interactive.
2. Tables render and reveal source on caret entry; no in-place cell editing.
3. Embeds and images are link chips, not inline content.
4. Mermaid diagrams use one fixed neutral theme.
5. Deep lists use a simple hanging indent; wrapped lines in deeply nested items do not realign exactly like Obsidian.
6. Reading view is read-only Live Preview (same renderer, markers always hidden, document locked).
7. Undo history is per view in split panes.

Also by design: notes with mixed or CR-only line endings open read-only (never rewritten), and invalid frontmatter
refuses Properties edits while the body stays editable.

## Owner follow-ups

- Rename-with-link-update wave (rename currently does not rewrite inbound links).
- In-place table editing.
- Foldable callouts.
- Embeds / transclusion and inline images.
- Run the manual side-by-side checklist above on the real vault and record results.
