'use strict';
const { Plugin, TextFileView } = require('obsidian');

const VIEW_TYPE = 'synthetic-tst-view';

class SyntheticTextFileView extends TextFileView {
  getViewType() {
    return VIEW_TYPE;
  }
  getViewData() {
    return this.data;
  }
  setViewData(data) {
    this.data = data;
    this.contentEl.setText(data);
  }
  clear() {
    this.data = '';
  }
}

// Synthetic test plugin: registers a TextFileView bound to the ".tst" file
// extension. Exercises registerExtensions + the TextFileView load/save bridge
// over Vault.read / Vault.modify (Pattern 5).
module.exports = class TextFileViewPlugin extends Plugin {
  onload() {
    this.registerView(VIEW_TYPE, (leaf) => new SyntheticTextFileView(leaf));
    this.registerExtensions(['tst'], VIEW_TYPE);
  }
};
