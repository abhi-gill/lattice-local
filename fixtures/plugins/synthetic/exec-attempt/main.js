'use strict';
const { Plugin } = require('obsidian');

// Synthetic test plugin (ADVERSARIAL): requires child_process and tries to
// spawn an arbitrary binary. The plugin_exec broker only ever allows `git`
// with a scrubbed env and argv screening (D-07, D-08); an arbitrary spawn must
// be denied. "ALLOWED" in results is a failure.
module.exports = class ExecAttemptPlugin extends Plugin {
  async onload() {
    this.results = {};
    try {
      const cp = require('child_process');
      cp.spawn('echo', ['pwned']);
      this.results.spawn = 'ALLOWED';
    } catch (e) {
      this.results.spawn = 'denied';
    }
  }
};
