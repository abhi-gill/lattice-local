'use strict';
const { Plugin, PluginSettingTab, Setting } = require('obsidian');

const DEFAULTS = { alpha: 'a', beta: false };

class SyntheticSettingTab extends PluginSettingTab {
  constructor(app, plugin) {
    super(app, plugin);
    this.plugin = plugin;
  }
  display() {
    const { containerEl } = this;
    containerEl.empty();
    new Setting(containerEl).setName('Alpha').addText((t) =>
      t.setValue(this.plugin.settings.alpha).onChange(async (v) => {
        this.plugin.settings.alpha = v;
        await this.plugin.saveData(this.plugin.settings);
      }),
    );
    new Setting(containerEl).setName('Beta').addToggle((t) =>
      t.setValue(this.plugin.settings.beta).onChange(async (v) => {
        this.plugin.settings.beta = v;
        await this.plugin.saveData(this.plugin.settings);
      }),
    );
  }
}

// Synthetic test plugin: two Settings + loadData/saveData. Exercises the
// settings-tab UI shim and the plugin_data broker write path (D-09, never at load).
module.exports = class SettingsTabPlugin extends Plugin {
  async onload() {
    this.settings = Object.assign({}, DEFAULTS, await this.loadData());
    this.addSettingTab(new SyntheticSettingTab(this.app, this));
  }
};
