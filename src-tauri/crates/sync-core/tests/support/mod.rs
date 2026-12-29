//! Shared test support for the sync-core convergence suites (plan 03-03, SYNC-01/05).
//!
//! `TempVault` (byte-exact fs oracle) and the bare-git init are implemented now; the engine/provider
//! drive loop in `TwoMachine::run_to_quiescence` is `unimplemented!()` until 03-08/03-11/03-14.
#![allow(dead_code)]

pub mod temp_vault;
pub mod two_machine;
