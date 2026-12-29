# OKF golden corpus

Synthetic OKF v0.2 vaults, linted ONCE by the real Node oracle (`scripts/okf-lint.mjs` from the
pinned markdown vault fixture) with a pinned clock. `expected.json` is the frozen output the
TS port (plan 06-08) is diffed against. Regenerate / verify with `node scripts/make-okf-golden.mjs [--check]`.

FIXED_NOW_ISO = 2026-10-25T12:00:00.000Z   (see `scripts/okf-fixed-clock.mjs`; TS tests reuse this constant)

All dated values are before 2000-01-01 or after 2100-01-01, so verdicts never sit near the clock.
Synthetic content only. Files are byte-exact (`-text` in .gitattributes).

## Vaults

| Vault | Purpose |
|---|---|
| `vault` | main corpus; rc turns the five default-off rules off, plus excludes |
| `vault-allrules` | empty rc: the five rc-off rules fire (status-value, recommended-title, recommended-description, prefer-absolute-links; recommended-log in vault-noindex) |
| `vault-severity` | rc overrides severities (warning->error, error->warning, off) |
| `vault-noindex` | no root index / log: recommended-index, recommended-log, okf-version-declared |
| `vault-version-unsupported` | `okf_version: "9.9"`: okf-version-supported |
| `vault-version-number` | `okf_version: 0.2` unquoted: okf-version-format |
| `vault-version-blank` | `okf_version: ""` treated as undeclared |
| `vault-version-index-nofm` | root index without frontmatter |

## `vault` files, per rule

- `missing-frontmatter.md` frontmatter-present; `bad-yaml.md`, `not-mapping.md`, `unterminated.md`, `dots-close.md`, `dup-keys.md`, `placeholder.md`, `alias-undefined.md` frontmatter-parseable
- `no-type.md`, `type-number.md`, `type-blank.md`, `empty-fm.md` type-required (missing and non-string variants)
- `tags-scalar.md`, `tags-mixed.md` tags-type
- `nested/index.md` index-frontmatter; `index.md` index-version-key (extra `owner` key)
- `log.md` log-date-format and log-date-order (root only); `nested/log.md` must NOT fire
- `links.md`, `nested/rel.md` valid-links (broken, root-relative, excluded targets, `X.MD`, code-masked links that must NOT fire, leaving the root)
- `generated-bad.md`, `generated-string.md`, `generated-nobys.md`, `generated-numby.md` generated-shape; `verified-bad.md` verified-shape; most files recommended-generated
- `stale-old.md` content-stale; `stale-future.md` must NOT fire; `stale-bad.md`, `stale-number.md` stale-after-format
- `sources-scalar.md`, `sources-entries.md` sources-shape; `footnotes.md` footnote-source-id
- `legacy.md` legacy-timestamp and legacy-citations; `legacy-codeonly.md` must NOT fire legacy-citations

## Parity hazards (`vault`)

- `crlf.md` CRLF; `bom.md`, `bom-no-type.md` BOM; `unterminated.md` unterminated fence; `dots-close.md` fence closed by `...` is unterminated
- `dup-keys.md` duplicate YAML keys; `placeholder.md` `{{AGENT_SLUG}}`; `alias.md`, `alias-undefined.md` YAML aliases
- `fence-with-leading-space.md`, `fence-trailing-space.md` not a frontmatter fence
- `.hidden/x.md` dotted dir (skipped); `node_modules/x.md`, `deep/node_modules/x.md`, `dist/x.md`, `coverage/x.md` ignored dirs
- `X.MD` uppercase extension; `readme.txt` non-markdown
- `nested/log.md`, `nested/index.md`, `nested/sub/index.md` non-root reserved files
- `draft-1.md`, `deep/draft-2.md` glob exclusion (basename); `scratch/n.md`, `ignored-dir/n.md` directory exclusion; `skipme.md` `./` entry; `secret/a.md`, `never.md` excluded via `_System/jobs.json` never_read
- `ünï/café.md`, `Zeta.md`, `alpha.md`, `_under.md` localeCompare sort order

Not in the corpus: dotted FILES (`.x.md`) and invalid UTF-8 (documented Lattice divergences), an unparseable `.okflintrc.json` (oracle exits 2 with no JSON), and `okf_version: "0.1"` (selects the v0.1 rule set, out of the v0.2 port scope).

`datetime-cases.json` is the Node 22 (V8) `isIso8601DateTime` verdict table.
