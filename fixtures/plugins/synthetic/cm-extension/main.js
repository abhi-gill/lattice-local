'use strict';
const { Plugin } = require('obsidian');
const { StateField } = require('@codemirror/state');

// Synthetic test plugin: registers a trivial CodeMirror StateField via
// registerEditorExtension. Exercises CM module identity — the StateField must
// be the editor's OWN @codemirror/state instance or it is rejected (Pitfall 2).
const trivialField = StateField.define({
  create() {
    return 0;
  },
  update(value) {
    return value;
  },
});

module.exports = class CmExtensionPlugin extends Plugin {
  onload() {
    this.registerEditorExtension(trivialField);
  }
};
