// One-shot generator for the adversarial byte-stability corpus (plan 00-06).
// Writes explicit Buffers so no tool normalizes EOL/BOM. Output is also committed.
import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const out = join(dirname(fileURLToPath(import.meta.url)), '..', 'fixtures', 'synthetic-vault');
mkdirSync(out, { recursive: true });
const w = (name, data) => writeFileSync(join(out, name), Buffer.isBuffer(data) ? data : Buffer.from(data, 'utf8'));

w('crlf.md', '---\r\ntitle: CRLF note\r\n---\r\n\r\nline one\r\nline two\r\n');
w('lf-no-final-newline.md', '# No final newline\n\nbody ends here');
w('bom.md', Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from('---\ntitle: bom\n---\nBOM body\n')]));
w('mixed-eol.md', 'lf line\ncrlf line\r\nlf again\ncrlf again\r\n');
w('cr-only.md', 'old mac\rline two\rline three\r');
w('empty.md', Buffer.alloc(0));
w('only-frontmatter.md', '---\n---\n');
w(
  'yaml-quirks.md',
  [
    '---',
    '# leading comment',
    'zeta: 1   # trailing comment',
    'alpha: two',
    'type: meeting',
    'type2: "meeting"',
    "single: 'it''s quoted'",
    'flow: [b, a,   c]',
    'literal: |',
    '  keep',
    '    indent',
    'folded: >',
    '  folded text',
    '  continues',
    'strip: |-',
    '  no trailing newline',
    'base: &anchor',
    '  k: v',
    'ref: *anchor',
    'trailing: value   ',
    'generated:',
    '  by: tool',
    '  nested:',
    '    deep: true',
    '---',
    '',
    'body\twith\ttabs',
    '',
  ].join('\n'),
);
w(
  'wikilinks.md',
  '# Links\n\n[[Note]] [[Note|alias]] [[Note#Heading]] [[a\\|b]] ![[embed.png]] ![[Note#^block]]\n\n#tag #nested/tag\n',
);
w('trailing-spaces-tabs.md', 'line with trailing spaces   \n\tindented with tab\n  \nlast line\t\n');
w(
  'canvas-tab-indented.canvas',
  '{\n\t"nodes": [\n\t\t{"z": 1.0, "id": "n1", "type": "text", "text": "hi", "x": -0, "y": 1.0, "width": 250, "height": 60, "extra": {"unknown": true}}\n\t],\n\t"edges": [],\n\t"zzz": null\n}',
);
w('canvas-minified.canvas', '{"nodes":[{"id":"a","type":"text","text":"x","x":0,"y":0,"width":10,"height":10}],"edges":[]}');
w(
  'canvas-pretty-lf.canvas',
  '{\n  "nodes": [\n    {\n      "id": "a",\n      "type": "text",\n      "text": "pretty",\n      "x": 0,\n      "y": 0,\n      "width": 10,\n      "height": 10\n    }\n  ],\n  "edges": []\n}\n',
);
w(
  'config.base',
  [
    '# Bases config',
    'filters:',
    '  and:',
    '    - \'file.hasTag("project")\'',
    '    - "status != \'done\'"',
    'formulas:',
    '  age: "(now() - file.ctime).days"   # days old',
    'views:',
    '  - type: table',
    '    name: "All"',
    '    order:',
    '      - file.name',
    '',
  ].join('\n'),
);
w('invalid-utf8.md', Buffer.from([0xff, 0xfe, 0x00, 0x41]));
w(
  'README-FIXTURES.md',
  [
    '# Synthetic corpus',
    '',
    'Adversarial inputs for the byte-stability harness. Never normalize these files.',
    '',
    '- crlf.md: all CRLF with final newline',
    '- lf-no-final-newline.md: LF, no trailing newline',
    '- bom.md: UTF-8 BOM prefix',
    '- mixed-eol.md: LF and CRLF lines',
    '- cr-only.md: classic-Mac CR line endings',
    '- empty.md: zero bytes',
    '- only-frontmatter.md: frontmatter fences only',
    '- yaml-quirks.md: comments, key order, quoting, block scalars, anchors',
    '- wikilinks.md: aliases, escaped pipes, embeds, tags',
    '- trailing-spaces-tabs.md: trailing whitespace and tabs',
    '- canvas-tab-indented.canvas: tab-indented JSON, no final newline, unknown keys, 1.0 and -0',
    '- canvas-minified.canvas: single-line JSON',
    '- canvas-pretty-lf.canvas: 2-space pretty JSON',
    '- config.base: Bases YAML with comments and quoted expressions',
    '- invalid-utf8.md: not UTF-8; must be refused, never lossily decoded',
    '',
  ].join('\n'),
);
