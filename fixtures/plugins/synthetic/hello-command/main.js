'use strict';
const { Plugin, Notice } = require('obsidian');

// Synthetic test plugin: registers a single command. Exercises the command
// registry shim surface (Plugin.addCommand + callback) — the happy path.
module.exports = class HelloCommandPlugin extends Plugin {
  onload() {
    this.addCommand({
      id: 'hello-command-say-hello',
      name: 'Say hello',
      callback: () => new Notice('Hello from the synthetic plugin'),
    });
  }
};
