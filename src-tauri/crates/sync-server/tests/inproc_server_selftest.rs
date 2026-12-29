//! Self-test for the in-process sync-server harness (plan 03-03).
//!
//! A top-level integration test is required for cargo to compile `tests/support/*` at all — a bare
//! `tests/support/` subdirectory is never built as its own test crate. This file pins the harness's
//! implemented surface (bind/spawn, `base_url`, per-instance store isolation, shutdown cleanup);
//! the raw-store hooks stay `unimplemented!()` until 03-09, so they are not exercised here.

mod support;

use support::inproc_server::InprocServer;

#[tokio::test]
async fn binds_localhost_and_exposes_base_url() {
    let server = InprocServer::start().await;
    let base = server.base_url();
    assert!(base.starts_with("http://127.0.0.1:"), "unexpected base_url: {base}");
    server.shutdown();
}

#[tokio::test]
async fn each_instance_is_isolated_and_cleaned_on_shutdown() {
    let a = InprocServer::start().await;
    let b = InprocServer::start().await;

    // Distinct ephemeral ports => independent servers.
    assert_ne!(a.base_url(), b.base_url(), "two instances must not share a port");

    // Distinct app-private SQLite dirs => per-test store isolation.
    assert_ne!(a.store_dir(), b.store_dir(), "two instances must not share a store dir");
    assert!(a.store_dir().is_dir(), "store dir should exist while running");

    let a_dir = a.store_dir().to_path_buf();
    a.shutdown();
    assert!(!a_dir.exists(), "store dir must be removed on shutdown");

    b.shutdown();
}
