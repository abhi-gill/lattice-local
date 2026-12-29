//! Shared test support for the sync-server integration suites (plan 03-03, D-15).
//!
//! The real axum router lands in 03-09; this harness fixes the API now (bind/spawn + raw-store
//! inspection hooks) so the RED suites in 03-05 call it without renegotiation.
#![allow(dead_code)]

pub mod inproc_server;
