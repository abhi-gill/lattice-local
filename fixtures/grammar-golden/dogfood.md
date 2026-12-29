# Dogfood checklist: metadata index vs Obsidian (owner action)

Manual, not automated. The grammar and resolution rules in `SPEC.md` marked as assumptions (A2 resolution
tie-break, A3 tag charset, table-escaped alias, heading markup stripping) must be confirmed against the real
vault before they are treated as settled.

1. Open a real markdown vault in Obsidian and in Lattice.
2. Compare Obsidian's "Unresolved links" count (Core plugin: Backlinks / Outgoing links, or the Graph "orphans"
   and unresolved toggle) with the unresolved total Lattice reports for the same vault.
3. Compare the Tags pane (names and counts, case-insensitively merged) with Lattice's tag list.
4. Spot check a few notes with duplicate basenames: the note Obsidian opens for `[[Name]]` must be the one
   Lattice resolves.
5. Record every disagreement as a corpus case in `cases.json` / `resolution.json` first, then change `SPEC.md`,
   then both implementations (TS extractor and the Rust `vault-index` crate).

Note: the `{{AGENT_SLUG}}` template note is expected to report a frontmatter error in both apps.
