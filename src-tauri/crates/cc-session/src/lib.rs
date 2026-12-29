//! LCC-30, option A1: Lattice signs in to an agentic-stack control center with its owner password.
//!
//! - `session`: the real `ControlCenterAuth` (`SessionAuth`): `POST /api/login`, the 12 h `cc_session` cookie held in memory only,
//!   one new login when it has expired or a read got 401, no retry loop after a refused password or a rate limit.
//! - `service`: the per-brain settings (the control-center URL, not a secret), the password (keychain only: set and clear, never
//!   read back) and the four dashboard calls (cached snapshot, refresh, cached history, one list page).
//!
//! This crate is the only code that reads the control-center password. `brain-client` (which holds the cache and the GET-only client)
//! and its credential-reader audit are untouched: the password never goes through them.
#![forbid(unsafe_code)]

pub mod service;
pub mod session;

pub use service::{
    BrainCtx, DashError, DashboardService, DashboardStatus, FileSettings, SettingsError,
    SettingsStore,
};
pub use session::SessionAuth;
