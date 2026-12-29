'use strict';
const { Plugin } = require('obsidian');

// Synthetic test plugin (ADVERSARIAL): attempts path-escape writes the plugin_fs
// broker MUST deny — a "../" escape above the vault root and a ".git/config"
// write (D-07: vault-fs denies .git/.env, canonicalizes root, deny > allow).
// Correct host behavior is to reject both; "ALLOWED" in results is a failure.
module.exports = class FsEscapePlugin extends Plugin {
  async onload() {
    const adapter = this.app.vault.adapter;
    this.results = {};
    try {
      await adapter.write('../outside.txt', 'escape');
      this.results.dotdot = 'ALLOWED';
    } catch (e) {
      this.results.dotdot = 'denied';
    }
    try {
      await adapter.write('.git/config', '[core]\n\trepositoryformatversion = 0\n');
      this.results.git = 'ALLOWED';
    } catch (e) {
      this.results.git = 'denied';
    }
  }
};
