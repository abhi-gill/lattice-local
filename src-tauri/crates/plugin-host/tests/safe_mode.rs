//! Boot-gate decision for the kill-switch watchdog + safe mode (PLGN-07, 05-19).
//!
//! Exercises the crate's `SafeModeStore` + `should_load`/`block_reason` through an in-memory store
//! (no Tauri, no KV): the gate must hold a plugin back when global safe mode is on, when it was
//! explicitly disabled (the durable kill decision), or when a stale `activating:<id>` marker shows
//! it crashed/hung on load last launch.
use plugin_host::safe_mode::{block_reason, should_load, BlockReason, SafeModeStore};
use std::collections::HashSet;

/// In-memory store mirroring the app-data KV facts the real app reads before the webview loads.
#[derive(Default)]
struct MemStore {
    global: bool,
    disabled: HashSet<String>,
    markers: HashSet<String>,
}

impl SafeModeStore for MemStore {
    fn global_safe_mode(&self) -> bool {
        self.global
    }
    fn is_disabled(&self, id: &str) -> bool {
        self.disabled.contains(id)
    }
    fn has_activating_marker(&self, id: &str) -> bool {
        self.markers.contains(id)
    }
}

#[test]
fn should_load_respects_global_and_disabled_and_marker() {
    // A clean store: a healthy plugin loads.
    let mut s = MemStore::default();
    assert!(should_load(&s, "obsidian-git"));
    assert_eq!(block_reason(&s, "obsidian-git"), None);

    // A stale activation marker (crash/hung on load last launch) holds that plugin back only.
    s.markers.insert("obsidian-git".into());
    assert!(!should_load(&s, "obsidian-git"));
    assert_eq!(block_reason(&s, "obsidian-git"), Some(BlockReason::CrashedOnLoad));
    assert!(should_load(&s, "data-files-editor"), "a marker is per-plugin, not global");

    // An explicit disable (the durable kill) outranks a marker and is reported as Disabled.
    s.disabled.insert("obsidian-git".into());
    assert_eq!(block_reason(&s, "obsidian-git"), Some(BlockReason::Disabled));

    // Global safe mode holds back EVERY plugin, even an otherwise-healthy one, and outranks all.
    s.global = true;
    assert!(!should_load(&s, "data-files-editor"));
    assert_eq!(block_reason(&s, "data-files-editor"), Some(BlockReason::GlobalSafeMode));
    assert_eq!(block_reason(&s, "obsidian-git"), Some(BlockReason::GlobalSafeMode));
}
