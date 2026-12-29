//! Shared test support for the auth suites (plan 03-03, AUTH-02/03).
//!
//! The mock issuer's endpoints are fully implemented (it is the fixture, not the SUT).
#![allow(dead_code)]

pub mod mock_issuer;

/// Install the ring crypto provider before the first `reqwest::Client::builder().build()` — reqwest
/// is built with `rustls-no-provider` (D-02), so a default provider must be set in-process first.
pub fn install_ring() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}
