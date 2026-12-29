# Lattice metadata grammar (single source of truth)

Both the Rust scanner (`vault-index`, plan 01-11) and the TS Lezer extractor (plan 01-10) implement exactly
this document and are tested against `cases.json` and `resolution.json` in this directory. When the two
disagree, this spec and the corpus win; change them here first. Vocabulary follows Obsidian's `CachedMetadata`
shape (reimplemented, not copied).

## a. Offsets and locations

- A location is `{ line, col, offset }`. `line` is 0-based. `col` and `offset` are measured in **UTF-16 code
  units** (the unit CodeMirror and JS strings use). Rust converts from byte offsets; do not report bytes.
- Lines are separated by `\n`. A preceding `\r` (CRLF) belongs to the previous line, so it counts toward that
  line's columns. `offset` is into the full text as handed in.
- A leading BOM (U+FEFF) is kept in the text and counts as one UTF-16 unit (the editor buffer keeps it).
- `position` is `{ start, end }`, `end` exclusive.

## b. Excluded ranges

Fenced code (backtick or tilde fences), indented code, inline code spans, HTML blocks (until the blank line),
and the frontmatter block are **excluded**: they never produce links, embeds, tags, headings, or blocks.
Tag matching additionally skips the interior of wikilinks and markdown-link destinations, so `[[#Heading]]`
and `[t](#sec)` never yield a tag. A backslash-escaped bracket (`\[\[x\]\]`) does not start a link.

## c. Links and embeds

Forms: `[[target]]`, `[[target|alias]]`, `[[target#Heading]]`, `[[target#^blockid]]`, `[[#Heading]]` and
`[[#^id]]` (same note), `![[embed]]` (embeds list), `[text](relative/path.md)` where the target is not a URL
(any scheme such as `https:` or `mailto:`), percent-decoded, `<...>` destinations allowed (may contain spaces),
and `![alt](relative/img.png)` (embeds list). A wikilink cannot span lines and cannot be empty. Inside a table
cell `\|` separates the alias (`[[a\|b]]` is link `a`, alias `b`; assumption, verify by dogfooding).

Entry fields: `link` = target plus subpath, without alias (decoded for markdown links); `original` = the full
source text of the construct; `displayText` = the alias or markdown link text, otherwise the link text as
written; `position` = span of `original`. Entries are in source order, duplicates kept.

## d. Tags (assumption A3, to be dogfooded)

`#` followed by one or more of letters, digits (Unicode `\p{L}`, `\p{N}`), `_`, `-`, `/`, with at least one
non-digit, preceded by start-of-text or a character that is not a letter, digit, `_`, `/`, `#`, or `&`.
`# Title` (hash then space) is a heading, not a tag. Case is preserved in the cache and compared
case-insensitively elsewhere. `position` covers the `#` and name. Frontmatter `tags`/`tag`: a list, or a
comma/space-separated string; reported as `frontmatterTags` (no leading `#`, case preserved).

## e. Headings

ATX (1 to 6 hashes) and setext (`=` level 1, `-` level 2). `heading` is the text with the closing hash
sequence, surrounding whitespace, and inline emphasis/code delimiters (`*`, `_`, `~~`, `==`, backticks) removed.
`position` covers the whole line (ATX) or both lines (setext), excluding the final line terminator.

## f. Blocks

`^id` (letters, digits, `-`) at the end of a line, preceded by whitespace or at line start. `position` covers
`^id`. `[[Note#^id]]` is a link, never a block definition.

## g. Frontmatter

Present only if line 1 is exactly `---` (a leading BOM is ignored first) and a later line is exactly `---` or
`...`. `frontmatterPosition` covers the opening fence through the end of the closing fence line. Parsed content
is JSON (`{}` when empty). Invalid YAML: `frontmatter: null`, `frontmatterError: true`, the block is still
recognized as excluded, and `frontmatterPosition` is still reported. Text after a failed or absent block is
scanned normally.

## h. Resolution (assumption A2)

`getFirstLinkpathDest(linkpath, source)`: strip the `#`/`^` subpath; an empty path resolves to the source.
Matching is case-insensitive. Order: (1) full vault-relative path, with or without `.md`; (2) else basename
match (`.md` optional for notes; non-note files such as `.png`, `.pdf`, `.canvas` match only with their
extension). Among several basename matches pick the **closest** to the source: longest shared leading folder
prefix with the source's folder, then shortest path, then lexicographic. Unmatched means unresolved. Per source,
resolved and unresolved counts are kept; backlinks are the inverse of the resolved map.
