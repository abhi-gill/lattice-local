//! sync-server binary — owner-gated deploy entrypoint (D-15).
//!
//! In-repo and compiled by CI, but real hosting is OWNER-GATED (like Phase-0 signing/notarization):
//! tests drive the router via the in-process harness, not this binary. It reads a bind address and
//! data directory from the environment and serves the real router.
//!
//!   SYNC_SERVER_ADDR      bind address        (default 127.0.0.1:8787)
//!   SYNC_SERVER_DATA_DIR  SQLite store dir    (default ./sync-server-data)

use std::path::PathBuf;
use std::sync::Arc;

fn main() -> std::io::Result<()> {
    let addr = std::env::var("SYNC_SERVER_ADDR").unwrap_or_else(|_| "127.0.0.1:8787".to_owned());
    let data_dir =
        std::env::var("SYNC_SERVER_DATA_DIR").unwrap_or_else(|_| "sync-server-data".to_owned());

    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async move {
        let store = Arc::new(
            sync_server::open_store(&PathBuf::from(&data_dir)).expect("open sync-server store"),
        );
        let app = sync_server::router::build(store);
        let listener = tokio::net::TcpListener::bind(&addr)
            .await
            .expect("bind sync-server address");
        eprintln!("sync-server listening on {addr} (owner-gated deploy, D-15)");
        axum::serve(listener, app).await.expect("serve sync-server");
    });
    Ok(())
}
