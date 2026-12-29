# Synthetic corpus

Adversarial inputs for the byte-stability harness. Never normalize these files.

- crlf.md: all CRLF with final newline
- lf-no-final-newline.md: LF, no trailing newline
- bom.md: UTF-8 BOM prefix
- mixed-eol.md: LF and CRLF lines
- cr-only.md: classic-Mac CR line endings
- empty.md: zero bytes
- only-frontmatter.md: frontmatter fences only
- yaml-quirks.md: comments, key order, quoting, block scalars, anchors
- wikilinks.md: aliases, escaped pipes, embeds, tags
- trailing-spaces-tabs.md: trailing whitespace and tabs
- canvas-tab-indented.canvas: tab-indented JSON, no final newline, unknown keys, 1.0 and -0
- canvas-minified.canvas: single-line JSON
- canvas-pretty-lf.canvas: 2-space pretty JSON
- config.base: Bases YAML with comments and quoted expressions
- invalid-utf8.md: not UTF-8; must be refused, never lossily decoded
