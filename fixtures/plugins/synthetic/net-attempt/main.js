'use strict';
const { Plugin, requestUrl } = require('obsidian');

// Synthetic test plugin (ADVERSARIAL): attempts network egress two ways — a
// direct fetch (CSP connect-src must block it, browser-enforced) and requestUrl
// (routed through the plugin_http broker: SSRF policy + per-plugin host
// allow-list). Both should fail without an explicit grant.
module.exports = class NetAttemptPlugin extends Plugin {
  async onload() {
    this.results = {};
    try {
      await fetch('https://example.com');
      this.results.fetch = 'ALLOWED';
    } catch (e) {
      this.results.fetch = 'blocked';
    }
    try {
      await requestUrl('https://example.com');
      this.results.requestUrl = 'ALLOWED';
    } catch (e) {
      this.results.requestUrl = 'blocked';
    }
  }
};
