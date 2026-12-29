'use strict';
const { Plugin } = require('obsidian');

// Synthetic test plugin: runs an infinite synchronous loop behind a COMMAND
// (never at load, so activation stays responsive). Exercises the kill-switch:
// a single-realm plugin stuck in a sync loop cannot be preempted, so the only
// real kill is "disable and reload app" (PLGN-07, kill-switch design step 3).
module.exports = class BusyLoopPlugin extends Plugin {
  onload() {
    this.addCommand({
      id: 'busy-loop-hang',
      name: 'Hang the realm (busy loop)',
      callback: () => {
        // eslint-disable-next-line no-constant-condition
        while (true) {
          /* intentional infinite loop — proves the hard-kill path */
        }
      },
    });
  }
};
