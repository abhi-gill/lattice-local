//! SYNC-03 end-to-end E2E sync integration (plan 03-15, D-06/D-07).
//!
//! These suites drive a REAL two-machine sync through the in-repo axum sync-server (03-09) with
//! end-to-end encryption on, and assert the load-bearing SYNC-03 guarantees against the server's
//! own persisted store:
//!   - `server_sees_only_ciphertext` — enabling E2E makes the server store ONLY ciphertext for note
//!     bodies AND their paths, keyed by an opaque random `file_id`; no plaintext path/content canary
//!     ever reaches the store (D-06). Under `--features neg_server_sees_plaintext` the client pushes
//!     plaintext and this test FAILS (03-18 runs the control).
//!   - `rename_is_meta_only` — a rename is a meta-only re-encrypt under a STABLE `file_id` (D-06).
//!   - `keyless_device_refuses` — a device with no VDK hits the E2E_LOCKED guard and writes nothing,
//!     never applying decrypted-looking bytes / never requesting plaintext (D-07).
//!   - `e2e_roundtrip_two_machines` — two enrolled devices converge byte-identically through the
//!     encrypted path (content decrypts, the new-remote-file path is recovered from decrypted meta).
//!
//! `emit_raw_store_dump_for_audit` is a no-op unless `LATTICE_E2E_DUMP` names a file; the static
//! ciphertext audit (`scripts/audit-e2e-ciphertext.mjs`) sets it to capture the real store dump.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sync_core::{
    CustomBackendProvider, DeviceId, E2eSync, Manifest, SyncEngine, SyncError, TokenProvider,
};
use sync_crypto::{decrypt_meta, E2eState, Vdk};
use sync_server::Store;
use tempfile::TempDir;
use vault_fs::{atomic_write, VaultRoot, WriteLog};

/// A deterministic shared Vault Data Key so BOTH enrolled machines derive the same per-file keys
/// (simulating two devices to which the VDK was wrapped). Tests only — the real VDK is random.
const KEY: [u8; 32] = [42u8; 32];

/// The seeded plaintext canaries. If ANY of these byte-substrings appears in the server's raw store
/// the server saw plaintext — a catastrophic E2E failure (D-06). Kept in sync with the canary list in
/// `scripts/audit-e2e-ciphertext.mjs`.
const CANARY_PATH: &str = "Secret/Diary.md";
const CANARY_BODY: &[u8] = b"# Secret Note\n\nlattice-plaintext-canary PLAINTEXT-CANARY body text\n";
const CANARIES: &[&[u8]] = &[
    b"Secret/Diary.md",
    b"# Secret Note",
    b"lattice-plaintext-canary",
    b"PLAINTEXT-CANARY",
];

const WELCOME: &[u8] = b"---\ntitle: Welcome\n---\n# Welcome\n\nSee [[Daily/2026-10-26]] for today.\n";

/// Bounds the convergence loop so a self-trigger loop can never hang the suite (Pattern 4).
const MAX_ROUNDS: usize = 32;

fn e2e_on() -> E2eState {
    E2eState { enabled: true, locked: false }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// A test machine: an owned temp vault + its E2E sync driver. `root_path` is kept so the test can
/// write/read notes directly on disk (a user edit), independent of the driver.
struct Machine {
    _dir: TempDir,
    root_path: PathBuf,
    sync: E2eSync,
}

/// Spin the real 03-09 router on an ephemeral localhost port, retaining an `Arc<Store>` clone so the
/// test can read EXACTLY what the server persisted (the ciphertext-canary assertion).
async fn spawn_server() -> (String, Arc<Store>, TempDir) {
    let store_dir = tempfile::tempdir().expect("store dir");
    let store = Arc::new(sync_server::open_store(store_dir.path()).expect("open store"));
    let app = sync_server::router::build(store.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind 127.0.0.1:0");
    let base = format!("http://{}", listener.local_addr().expect("local addr"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base, store, store_dir)
}

fn token_provider(tok: String) -> TokenProvider {
    Arc::new(move || tok.clone())
}

/// Build one machine bound to `base`, carrying `token`, with `vdk` (None = keyless) and `e2e` state.
fn build_machine(base: &str, token: TokenProvider, vdk: Option<Vdk>, e2e: E2eState) -> Machine {
    let dir = tempfile::tempdir().expect("vault dir");
    let root_path = dir.path().to_path_buf();
    let root = VaultRoot::new(dir.path()).expect("canonical vault root");
    let manifest = Manifest::open_in_memory().expect("in-memory manifest");
    let device = DeviceId::generate();
    let provider = CustomBackendProvider::new(base, token, true).expect("provider");
    let engine = SyncEngine::new(root, manifest, WriteLog::new(), device, provider);
    Machine { _dir: dir, root_path, sync: E2eSync::new(engine, vdk, e2e) }
}

fn write_note(root: &Path, rel: &str, bytes: &[u8]) {
    let abs = root.join(rel);
    if let Some(parent) = abs.parent() {
        std::fs::create_dir_all(parent).expect("create parent dirs");
    }
    atomic_write(&abs, bytes).expect("atomic write");
}

fn read_note(root: &Path, rel: &str) -> Vec<u8> {
    std::fs::read(root.join(rel)).expect("read note")
}

/// Every non-dotfile under `root`, by relative path (forward-slash) — a byte-exact convergence oracle.
fn tree(root: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn walk(base: &Path, dir: &Path, out: &mut std::collections::BTreeMap<String, Vec<u8>>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            walk(base, &path, out);
        } else if path.is_file() {
            let bytes = std::fs::read(&path).unwrap_or_default();
            let rel = path.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
            out.insert(rel, bytes);
        }
    }
}

/// Drive both machines to a fixed point, bounded by `MAX_ROUNDS`.
async fn converge(a: &Machine, b: &Machine) {
    for _ in 0..MAX_ROUNDS {
        let w0 = a.sync.sync_once().await.expect("machine a sync_once");
        let w1 = b.sync.sync_once().await.expect("machine b sync_once");
        if !w0 && !w1 {
            return;
        }
    }
    panic!("two machines did not converge within MAX_ROUNDS ({MAX_ROUNDS})");
}

async fn one_account(base: &str) -> TokenProvider {
    let token = sync_core::create_account_and_token(base, "lattice-e2e", "s3cret-passphrase-xyz", true)
        .await
        .expect("account + session");
    token_provider(token)
}

/// SYNC-03 / D-06: with E2E on, the server store holds ONLY ciphertext (content + path) under an
/// opaque `file_id` — never a plaintext path or body canary. (Negative control flips this.)
#[tokio::test]
async fn server_sees_only_ciphertext() {
    let (base, store, _sd) = spawn_server().await;
    let tp = one_account(&base).await;
    let m0 = build_machine(&base, tp, Some(Vdk::from_bytes(KEY)), e2e_on());

    write_note(&m0.root_path, CANARY_PATH, CANARY_BODY);
    m0.sync.sync_once().await.expect("encrypted push");

    let dump = store.all_blobs().expect("raw store dump");
    assert_eq!(dump.len(), 1, "exactly one object stored");
    let rec = &dump[0];

    // The object is keyed by the opaque random file_id the engine minted — NOT the plaintext path.
    let fid = m0.sync.engine().manifest().by_path(CANARY_PATH).unwrap().unwrap().file_id;
    assert_eq!(rec.file_id, fid.as_str(), "server indexes by the opaque file_id (D-06)");
    assert_ne!(rec.file_id, CANARY_PATH, "the path is never a server key");

    // Neither the path nor the body canary appears anywhere in the persisted ciphertext (D-06).
    let mut raw = rec.meta_ct.clone();
    raw.extend_from_slice(&rec.blob_ct);
    for canary in CANARIES {
        assert!(
            !contains(&raw, canary),
            "plaintext canary {:?} leaked into the server store (E2E failure)",
            String::from_utf8_lossy(canary),
        );
    }
}

/// SYNC-03 / D-06: a rename is a meta-only re-encrypt under a STABLE file_id — the server keeps the
/// same opaque id and the decrypted meta now carries the new path.
#[tokio::test]
async fn rename_is_meta_only() {
    let (base, store, _sd) = spawn_server().await;
    let tp = one_account(&base).await;
    let m0 = build_machine(&base, tp, Some(Vdk::from_bytes(KEY)), e2e_on());

    write_note(&m0.root_path, "Notes/Old.md", b"# A note\n");
    m0.sync.sync_once().await.expect("initial push");
    let fid = m0.sync.engine().manifest().by_path("Notes/Old.md").unwrap().unwrap().file_id;

    // Move the file on disk, then record the rename through the E2E driver (meta-only re-encrypt).
    write_note(&m0.root_path, "Notes/New.md", b"# A note\n");
    std::fs::remove_file(m0.root_path.join("Notes/Old.md")).unwrap();
    m0.sync.rename(&fid, "Notes/New.md").await.expect("rename");

    let dump = store.all_blobs().expect("raw store dump");
    assert_eq!(dump.len(), 1, "still ONE object — the file_id is stable across rename (D-06)");
    assert_eq!(dump[0].file_id, fid.as_str(), "the opaque file_id did not change");

    // The new path lives ONLY inside the (re-encrypted) meta; the server never saw it in clear.
    let meta = decrypt_meta(&Vdk::from_bytes(KEY), fid.as_str(), &dump[0].meta_ct)
        .expect("meta decrypts under the shared VDK");
    assert_eq!(meta.path, "Notes/New.md", "rename re-encrypted meta to the new path");
    for canary in [b"Notes/Old.md".as_slice(), b"Notes/New.md".as_slice()] {
        let mut raw = dump[0].meta_ct.clone();
        raw.extend_from_slice(&dump[0].blob_ct);
        assert!(!contains(&raw, canary), "a plaintext path leaked after rename");
    }
}

/// SYNC-03 / D-07: a keyless device on an E2E vault hits the hard E2E_LOCKED guard — it refuses to
/// sync, returns `sync/e2e_locked`, and writes NOTHING (never a decrypted-looking byte).
#[tokio::test]
async fn keyless_device_refuses() {
    let (base, store, _sd) = spawn_server().await;
    let tp = one_account(&base).await;

    // An enrolled machine publishes an encrypted note.
    let m0 = build_machine(&base, tp.clone(), Some(Vdk::from_bytes(KEY)), e2e_on());
    write_note(&m0.root_path, CANARY_PATH, CANARY_BODY);
    m0.sync.sync_once().await.expect("encrypted push");
    assert_eq!(store.all_blobs().unwrap().len(), 1);

    // A second device with NO VDK (no device key, no recovery) on the same e2e vault.
    let keyless = build_machine(&base, tp, None, e2e_on());
    let err = keyless.sync.sync_once().await.expect_err("keyless device must refuse");
    assert_eq!(err, SyncError::E2eLocked, "keys_required / e2e_locked, never plaintext (D-07)");
    assert_eq!(err.code(), "sync/e2e_locked");

    // It wrote nothing: the keyless vault is still empty (no decrypted-looking bytes, no ciphertext).
    assert!(tree(&keyless.root_path).is_empty(), "a locked device must not write any bytes (D-07)");
}

/// SYNC-03 / D-06: two enrolled devices converge byte-identically through the encrypted path — the
/// pulling device recovers the new file's path from decrypted meta and decrypts the content.
#[tokio::test]
async fn e2e_roundtrip_two_machines() {
    let (base, _store, _sd) = spawn_server().await;
    let tp = one_account(&base).await;
    let m0 = build_machine(&base, tp.clone(), Some(Vdk::from_bytes(KEY)), e2e_on());
    let m1 = build_machine(&base, tp, Some(Vdk::from_bytes(KEY)), e2e_on());

    write_note(&m0.root_path, "Welcome.md", WELCOME);
    converge(&m0, &m1).await;

    assert_eq!(
        read_note(&m1.root_path, "Welcome.md"),
        WELCOME,
        "machine 1 decrypted machine 0's note byte-identical (path recovered from meta)",
    );
    assert_eq!(tree(&m0.root_path), tree(&m1.root_path), "both vaults converged byte-for-byte");
}

/// Capture the REAL server raw-store dump for the static ciphertext audit
/// (`scripts/audit-e2e-ciphertext.mjs`). A no-op unless `LATTICE_E2E_DUMP` names an output file, so a
/// plain `cargo test` never requires the env var.
#[tokio::test]
async fn emit_raw_store_dump_for_audit() {
    let Ok(out_path) = std::env::var("LATTICE_E2E_DUMP") else {
        return;
    };
    let (base, store, _sd) = spawn_server().await;
    let tp = one_account(&base).await;
    let m0 = build_machine(&base, tp, Some(Vdk::from_bytes(KEY)), e2e_on());

    write_note(&m0.root_path, CANARY_PATH, CANARY_BODY);
    m0.sync.sync_once().await.expect("encrypted push");

    // The dump is the exact persisted bytes: opaque file_id (ASCII) + meta_ct + blob_ct per record.
    let mut raw = Vec::new();
    for rec in store.all_blobs().expect("raw store dump") {
        raw.extend_from_slice(rec.file_id.as_bytes());
        raw.push(b'\n');
        raw.extend_from_slice(&rec.meta_ct);
        raw.extend_from_slice(&rec.blob_ct);
        raw.push(b'\n');
    }
    std::fs::write(&out_path, &raw).expect("write raw-store dump for audit");
}
