//! Global safe mode + the kill-switch load watchdog (PLGN-07, kill-switch design steps 3-4).
//!
//! The boot gate: the app must decide, in Rust and BEFORE the webview loads any plugin, whether a
//! plugin may start. Three persisted facts decide it, all held in the app-data KV (Rust-only, never
//! the vault, never a plugin `data.json`):
//!   - a GLOBAL safe-mode toggle — launch with every plugin disabled;
//!   - a per-plugin `disabled` flag — the durable kill-switch decision (`plugin:<id>:disabled`,
//!     persisted FIRST by `plugin_deactivate` so a crash mid-kill still sticks);
//!   - a per-plugin `activating:<id>` marker — written just before `onload` and cleared after
//!     `onLayoutReady`; if it is STILL set on the next launch the plugin crashed or hung while
//!     loading, so it must start disabled and the user be told (the watchdog, design step 3).
//!
//! This crate owns only the DECISION, so it is unit-testable without Tauri. The app implements
//! `SafeModeStore` over its `KvStore`; the webview boot sequence reads the same KV keys through the
//! existing `app_state_get` command and mirrors this logic in `loader/safe-mode.ts`. 05-19 edits
//! ONLY this file in the crate (never `lib.rs`).

/// Read-side of the persisted plugin-boot state. The app implements this over its app-data KV; the
/// in-memory test impl lives in `tests/safe_mode.rs`.
pub trait SafeModeStore {
    /// Whether the app should start with ALL plugins disabled (the global safe-mode toggle).
    fn global_safe_mode(&self) -> bool;
    /// Whether this plugin was persisted `disabled` — the durable kill-switch decision.
    fn is_disabled(&self, id: &str) -> bool;
    /// Whether a stale `activating:<id>` marker remains — the plugin crashed/hung on load last launch.
    fn has_activating_marker(&self, id: &str) -> bool;
}

/// Why a plugin was held back at boot (so the UI can tell the user honestly). `None` == it loads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockReason {
    /// Global safe mode is on — every plugin is held back this launch.
    GlobalSafeMode,
    /// This plugin was explicitly disabled (kill-switch) and stays disabled until re-enabled.
    Disabled,
    /// A stale activation marker means the plugin crashed or hung during its last load (watchdog).
    CrashedOnLoad,
}

/// The boot gate (PLGN-07). A plugin loads only when NOT in global safe mode, NOT disabled, and NOT
/// carrying a stale activation marker. Evaluated in Rust before the webview mounts any plugin.
pub fn should_load(store: &dyn SafeModeStore, id: &str) -> bool {
    block_reason(store, id).is_none()
}

/// The first reason `id` is held back at boot, or `None` if it is clear to load. Order is
/// deliberate: a global safe-mode launch reports `GlobalSafeMode` even for an otherwise-healthy
/// plugin, and an explicit `disabled` outranks a stale marker.
pub fn block_reason(store: &dyn SafeModeStore, id: &str) -> Option<BlockReason> {
    if store.global_safe_mode() {
        return Some(BlockReason::GlobalSafeMode);
    }
    if store.is_disabled(id) {
        return Some(BlockReason::Disabled);
    }
    if store.has_activating_marker(id) {
        return Some(BlockReason::CrashedOnLoad);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    struct S {
        global: bool,
        disabled: bool,
        marker: bool,
    }
    impl SafeModeStore for S {
        fn global_safe_mode(&self) -> bool {
            self.global
        }
        fn is_disabled(&self, _id: &str) -> bool {
            self.disabled
        }
        fn has_activating_marker(&self, _id: &str) -> bool {
            self.marker
        }
    }

    #[test]
    fn clean_store_loads() {
        let s = S { global: false, disabled: false, marker: false };
        assert!(should_load(&s, "x"));
        assert_eq!(block_reason(&s, "x"), None);
    }

    #[test]
    fn disabled_outranks_marker() {
        let s = S { global: false, disabled: true, marker: true };
        assert_eq!(block_reason(&s, "x"), Some(BlockReason::Disabled));
    }

    #[test]
    fn global_outranks_everything() {
        let s = S { global: true, disabled: true, marker: true };
        assert_eq!(block_reason(&s, "x"), Some(BlockReason::GlobalSafeMode));
        assert!(!should_load(&s, "x"));
    }
}
