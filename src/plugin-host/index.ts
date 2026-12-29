// src/plugin-host — obsidian-API compatibility shim layer (Phase 5).
//
// Files in this directory may reach the Rust core ONLY through src/ipc (D-04/D-07);
// importing @tauri-apps/* directly is lint-banned here. The innerHTML/{@html} sink
// bans (L-09) govern OUR shim code in this zone, NOT third-party plugin code (which
// runs in-realm per D-01 and is outside lint scope). eval / new Function / require are
// forbidden in shim source (the shipping CSP forbids eval, D-02). moment/buffer are
// lazy-imported inside plugin-wrapper scope only (enforced in the later loader plan).

/** Placeholder marker so the plugin-host ESLint zone is active from day one (05-02). */
export const PLUGIN_HOST_ZONE = "plugin-host" as const;
