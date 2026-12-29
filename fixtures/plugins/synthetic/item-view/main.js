'use strict';
const { Plugin, ItemView } = require('obsidian');

const VIEW_TYPE = 'synthetic-item-view';

class SyntheticItemView extends ItemView {
  getViewType() {
    return VIEW_TYPE;
  }
  getDisplayText() {
    return 'Synthetic item view';
  }
  async onOpen() {
    this.contentEl.setText('synthetic item view');
  }
  async onClose() {}
}

// Synthetic test plugin: registers a custom ItemView. Exercises the view-type
// registry + ItemView hosting in the Workspace facade (Pattern 5).
module.exports = class ItemViewPlugin extends Plugin {
  onload() {
    this.registerView(VIEW_TYPE, (leaf) => new SyntheticItemView(leaf));
  }
};
