# YAML frontmatter edit corpus

`cases.json` is the target for the surgical frontmatter editor (hand-written expectations, not generated).

Case shape: `{ id, text, edits: [{ op: "set"|"add"|"delete", key, value?, expectText, label? }] }` or
`{ id, text, invalid: true }`. Each edit is applied **independently** to the original `text`; `expectText` is the
full document after the edit and tests assert byte-exact equality.

Policies encoded here:
- Splice only the touched key's byte range; everything else (comments, spacing, quote style, flow/block style,
  anchors, trailing whitespace, line endings, BOM, key order) is untouched.
- `set` on a missing key behaves as `add`; `add` appends after the last key; new lines use the document's EOL.
- `delete` removes the key line(s) including nested/block-scalar lines and the key's own trailing comment; a
  comment on its own line above the key is kept (assumption A10). Deleting a missing key is a no-op.
- Strings that need quoting are written with double quotes; lists are written block style.
- `invalid` documents (duplicate keys, unclosed flow, `{{PLACEHOLDER}}` templates) refuse every edit and the
  bytes stay identical.
- No frontmatter + `add` creates a `---` block; a CLOSING `...` fence is preserved.
