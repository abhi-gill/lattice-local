//! `plugin-host`: the privileged Rust core of the Lattice plugin-compat layer (Phase 5, plan 05-05).
//!
//! This crate owns the three decisions a webview must never be trusted with:
//!   1. **Integrity** — the curated manifest (`manifest`) ships inside the app and verifies served /
//!      activated bytes against a pinned sha256 before anything runs (D-12, fail closed on mismatch).
//!   2. **Identity** — `plugin_activate` mints a random per-activation token held in the `token` table;
//!      brokers trust that token, never a JS-supplied plugin id (D-05). Tokens are never persisted
//!      and never logged (redacted `Debug`).
//!   3. **Authorization** — the `grants` evaluator decides effects **deny > allow**, with
//!      unknown-resource = deny and unknown/revoked-token = deny (D-05).
//!
//! The broker effect modules (`fs`, `data`, `http`, `exec`) plus the policy modules (`confirm`,
//! `exec_policy`, `safe_mode`) are declared here as NotImplemented stubs so each later broker / kill
//! plan (05-06 grants+confirm, 05-07 fs+data, 05-08 http, 05-09 exec+exec_policy, 05-19
//! safe_mode+kill) edits ONLY its own module file — never this `lib.rs` and never the register-once
//! `src/commands/plugins.rs` surface (D-04).

pub mod confirm;
pub mod data;
pub mod exec;
pub mod exec_policy;
pub mod fs;
pub mod grants;
pub mod http;
pub mod manifest;
pub mod safe_mode;
pub mod token;

pub use grants::{authorize, GrantRule, Grants, Resource};
pub use manifest::{curated_set, verify_bytes, CompatStatus, CuratedPlugin};
pub use token::{Activation, PluginToken, TokenTable};

/// Typed, non-leaking plugin-host error. Never contains a token value or a filesystem path that
/// would leak privileged detail to the webview; the command layer maps it onto `AppError`.
#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    /// A broker body that a later Phase-5 plan will fill. Carries the command name only.
    #[error("not implemented: {0}")]
    NotImplemented(&'static str),
    /// Grant evaluation refused the effect (deny match, no allow match, or unknown/revoked token).
    #[error("denied")]
    Denied,
    /// No curated plugin with this id, or it is not installed.
    #[error("unknown plugin")]
    UnknownPlugin,
    /// Malformed input (never echoes the offending value).
    #[error("invalid: {0}")]
    Invalid(&'static str),
    /// Served / installed bytes did not match the pinned sha256 (D-12 fail-closed).
    #[error("hash mismatch")]
    HashMismatch,
    /// An I/O failure, with a short non-sensitive description.
    #[error("io: {0}")]
    Io(String),
}
