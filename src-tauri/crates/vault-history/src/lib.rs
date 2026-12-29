//! Local file-recovery history (NAV-12): gzip snapshots in a private SQLite DB outside the vault.
//! This crate never logs; note content, paths and hashes must not reach any log.
#![forbid(unsafe_code)]

pub mod policy;
mod store;

pub use store::{Clock, FixedClock, HistoryEntry, HistoryError, HistoryStore, SystemClock};
