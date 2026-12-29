//! Shared test support for brain-client (and, via `#[path]`, lattice integration tests).
#![allow(dead_code)]

pub mod recording_server;

/// Must run before the first `reqwest::Client::builder().build()` in the process (reqwest is
/// built with `rustls-no-provider`; see 04-SPIKE.md).
pub fn install_ring() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// reqwest client with redirects disabled, as production clients are.
pub fn no_redirect_client() -> reqwest::Client {
    install_ring();
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}
