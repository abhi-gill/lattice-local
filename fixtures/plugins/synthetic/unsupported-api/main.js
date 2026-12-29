'use strict';
const { Plugin, htmlToMarkdown } = require('obsidian');

// Synthetic test plugin: calls a documented-but-unimplemented obsidian member
// (htmlToMarkdown — listed as loud-unsupported in 05-RESEARCH). Exercises the
// loud-fail contract: a documented member that is not implemented must throw
// UnsupportedApiError and record a compat hit, never return undefined silently
// (PLGN-05 success criterion 1, Pitfall 3).
module.exports = class UnsupportedApiPlugin extends Plugin {
  onload() {
    this.result = htmlToMarkdown('<p>hello</p>');
  }
};
