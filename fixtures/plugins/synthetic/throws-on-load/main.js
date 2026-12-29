'use strict';
const { Plugin } = require('obsidian');

// Synthetic test plugin (ADVERSARIAL): throws inside onload. Exercises the
// activation watchdog + safe-mode start path (PLGN-07): the host writes an
// "activating:<id>" marker before onload; a throw must be contained (the host
// survives) and the plugin reported as failed, not silently half-loaded.
module.exports = class ThrowsOnLoadPlugin extends Plugin {
  onload() {
    throw new Error('synthetic throws-on-load failure');
  }
};
