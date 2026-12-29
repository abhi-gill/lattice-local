//! `plugin_data` broker tests (05-07, D-09, Pitfall 5): the locked atomic `data.json` writer that
//! never writes at load, enforces a size cap, derives its path from the token (not an argument), and
//! routes secret-shaped keys to the keychain instead of plaintext.

use plugin_host::data::handle;
use plugin_host::token::Activation;
use plugin_host::{Grants, TokenTable};
use secrets::{ExposeSecret, MemoryStore, SecretKey, SecretStore};
use serde_json::json;
use vault_fs::VaultRoot;

/// A vault + token table + minted `demo` activation, plus an in-memory keychain.
fn setup() -> (tempfile::TempDir, VaultRoot, TokenTable, String, MemoryStore) {
    let d = tempfile::tempdir().unwrap();
    let root = VaultRoot::new(d.path()).unwrap();
    let base = root.path().join(".obsidian/plugins/demo").to_string_lossy().into_owned();
    let table = TokenTable::new();
    let token = table
        .mint(Activation { id: "demo".into(), grants: Grants::default(), base_path: base })
        .into_string();
    (d, root, table, token, MemoryStore::new())
}

fn data_file(root: &VaultRoot) -> std::path::PathBuf {
    root.path().join(".obsidian/plugins/demo/data.json")
}

/// No temp (`.lattice-tmp-`) file should survive an atomic write.
fn no_temp_files(root: &VaultRoot) -> bool {
    let dir = root.path().join(".obsidian/plugins/demo");
    match std::fs::read_dir(&dir) {
        Ok(rd) => !rd.flatten().any(|e| {
            e.file_name().to_string_lossy().starts_with(vault_fs::TEMP_PREFIX)
        }),
        Err(_) => true,
    }
}

#[test]
fn load_never_writes() {
    let (_d, root, table, token, store) = setup();
    // Missing file => `{}` and nothing created on disk (D-09: never write at load).
    let out = handle(&table, &token, &json!({ "op": "get" }), &root, &store).unwrap();
    assert_eq!(out["data"], json!({}));
    assert!(!data_file(&root).exists(), "load must not create data.json");

    // Existing file => returned verbatim and left byte-for-byte unchanged.
    std::fs::create_dir_all(root.path().join(".obsidian/plugins/demo")).unwrap();
    std::fs::write(data_file(&root), br#"{"existing":true}"#).unwrap();
    let before = std::fs::read(data_file(&root)).unwrap();
    let out = handle(&table, &token, &json!({ "op": "get" }), &root, &store).unwrap();
    assert_eq!(out["data"], json!({ "existing": true }));
    assert_eq!(std::fs::read(data_file(&root)).unwrap(), before, "load must not rewrite data.json");
}

#[test]
fn save_atomic() {
    let (_d, root, table, token, store) = setup();
    let op = json!({ "op": "save", "data": { "a": 1, "nested": { "b": "x" } } });
    handle(&table, &token, &op, &root, &store).unwrap();
    let on_disk: serde_json::Value =
        serde_json::from_slice(&std::fs::read(data_file(&root)).unwrap()).unwrap();
    assert_eq!(on_disk, json!({ "a": 1, "nested": { "b": "x" } }));
    assert!(no_temp_files(&root), "atomic write must leave no temp file behind");
}

#[test]
fn oversize_rejected() {
    let (_d, root, table, token, store) = setup();
    let huge = "z".repeat(2 * 1024 * 1024); // 2 MiB > 1 MiB cap
    let op = json!({ "op": "save", "data": { "blob": huge } });
    assert!(handle(&table, &token, &op, &root, &store).is_err(), "oversize save must be rejected");
    assert!(!data_file(&root).exists(), "rejected save must not touch disk");
}

#[test]
fn secret_key_routed_to_keychain_not_plaintext() {
    let (_d, root, table, token, store) = setup();
    let op = json!({ "op": "save", "data": { "localApiToken": "SUPERSECRET", "theme": "dark" } });
    let out = handle(&table, &token, &op, &root, &store).unwrap();

    // The secret value is NOWHERE in the on-disk JSON, nor echoed back to the caller.
    let raw = std::fs::read_to_string(data_file(&root)).unwrap();
    assert!(!raw.contains("SUPERSECRET"), "secret must not be written in plaintext");
    assert!(!out.to_string().contains("SUPERSECRET"), "secret must not be echoed back");
    // Non-secret keys round-trip untouched.
    let on_disk: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(on_disk["theme"], "dark");

    // The real value lives in the keychain, keyed per plugin + key.
    let sk = SecretKey::new("plugin", "demo/localApiToken").unwrap();
    let got = store.get(&sk).unwrap().expect("secret stored in keychain");
    assert_eq!(got.expose_secret(), "SUPERSECRET");
}

#[test]
fn path_is_from_token_not_arg() {
    let (_d, root, table, token, store) = setup();
    // Misleading `id`/`path` fields in the payload must NOT redirect the write.
    let op = json!({ "op": "save", "data": { "id": "evil", "path": "../../evil", "v": 1 } });
    handle(&table, &token, &op, &root, &store).unwrap();

    // The write lands at the token-derived path only.
    assert!(data_file(&root).exists(), "write must target the token's own data.json");
    assert!(!root.path().join("evil").exists(), "no payload-controlled path is ever written");
    assert!(!root.path().parent().unwrap().join("evil").exists(), "no escape outside the vault");
    let on_disk: serde_json::Value =
        serde_json::from_slice(&std::fs::read(data_file(&root)).unwrap()).unwrap();
    assert_eq!(on_disk["v"], 1);
}
