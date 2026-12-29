//! In-process localhost sync-server harness (plan 03-03, D-15).
//!
//! `InprocServer::start()` binds `127.0.0.1:0`, spawns the axum router on a tokio task, and hands
//! back `base_url()` for a real `reqwest` 0.13 client to drive. Each instance owns an app-private
//! temp directory for its SQLite store (per-test isolation), removed when the server is dropped or
//! `shutdown()` is called.
//!
//! The real router is wired in **03-09**; until then `start()` serves an empty `axum::Router::new()`
//! placeholder so the harness (and the suites that call it) compile today. The raw-store inspection
//! hooks — `raw_store_dump()` / `raw_bytes()` — are `unimplemented!()` naming 03-09; they return
//! EXACTLY the bytes the server persists, which the ciphertext-canary audit in 03-15 reads to prove
//! nothing plaintext ever reaches disk (threat T-03-03-1).

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use sync_server::{BlobRecord, Store};
use tempfile::TempDir;

/// An axum sync-server running in-process on an ephemeral localhost port.
pub struct InprocServer {
    addr: SocketAddr,
    /// App-private, per-instance SQLite store dir (per-test isolation); removed on drop/shutdown.
    store_dir: TempDir,
    /// A handle to the same store the router serves, for the raw-store inspectors (03-15 canary).
    store: Arc<Store>,
    task: tokio::task::JoinHandle<()>,
}

impl InprocServer {
    /// Bind `127.0.0.1:0`, create an app-private temp store dir, and spawn the router.
    pub async fn start() -> Self {
        let store_dir = tempfile::Builder::new()
            .prefix("lattice-syncsrv-")
            .tempdir()
            .expect("create app-private temp store dir");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().expect("local addr");

        // 03-09: the real router — opaque-id ciphertext blob store + argon2id accounts + per-user
        // auth — bound to this instance's app-private SQLite dir. A second `Arc` clone is retained
        // so the raw-store inspectors can read exactly what the server persisted.
        let store = Arc::new(sync_server::open_store(store_dir.path()).expect("open store"));
        let app = sync_server::router::build(store.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        Self { addr, store_dir, store, task }
    }

    /// `http://127.0.0.1:PORT` — the base a `reqwest` 0.13 client prefixes onto each route.
    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// The app-private SQLite store directory backing this instance (per-test isolation).
    pub fn store_dir(&self) -> &Path {
        self.store_dir.path()
    }

    /// Stop the server and remove its app-private store dir.
    pub fn shutdown(self) {
        self.task.abort();
        // `store_dir` (a `TempDir`) is dropped here, removing the per-instance SQLite directory.
    }

    /// Every stored object, decoded from the server's persisted form (03-15 ciphertext canary).
    pub fn raw_store_dump(&self) -> Vec<BlobRecord> {
        self.store.all_blobs().expect("read persisted blob records")
    }

    /// The exact ciphertext bytes the server persisted, concatenated (`meta_ct` then `blob_ct` per
    /// record) — the ciphertext-canary audit (03-15) greps these for any plaintext note content or
    /// location (threat T-03-03-1 / T-03-09-2).
    pub fn raw_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for rec in self.raw_store_dump() {
            out.extend_from_slice(&rec.meta_ct);
            out.extend_from_slice(&rec.blob_ct);
        }
        out
    }
}

impl Drop for InprocServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}
