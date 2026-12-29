//! `plugin_fs` broker denial + WriteLog integration tests (05-07, PLGN-06). These back the 05-21
//! negative control `neg_plugin_fs_escape`: path escape, symlink escape, `.git`/`.env`, other
//! plugins' dirs, and unknown token must all deny; the own-dir carve-out must allow; a note write
//! must land in the WriteLog so the watcher suppresses the echo (Pitfall 7).

use plugin_host::fs::handle;
use plugin_host::token::Activation;
use plugin_host::{GrantRule, Grants};
use plugin_host::TokenTable;
use serde_json::json;
use vault_fs::{VaultRoot, WriteLog};

fn allow(rules: Vec<GrantRule>) -> Grants {
    Grants { allow: rules, deny: vec![] }
}

/// A vault + token table + minted `demo` activation carrying `grants`.
fn setup(grants: Grants) -> (tempfile::TempDir, VaultRoot, WriteLog, TokenTable, String) {
    let d = tempfile::tempdir().unwrap();
    let root = VaultRoot::new(d.path()).unwrap();
    let base = root.path().join(".obsidian/plugins/demo").to_string_lossy().into_owned();
    let table = TokenTable::new();
    let token = table
        .mint(Activation { id: "demo".into(), grants, base_path: base })
        .into_string();
    (d, root, WriteLog::new(), table, token)
}

#[test]
fn unknown_token_denied() {
    let (_d, root, wl, table, _token) = setup(allow(vec![GrantRule::FsVaultRead]));
    let op = json!({ "op": "read", "path": "a.md" });
    // A token that was never minted resolves to nothing (D-05) => deny.
    assert!(handle(&table, "00ff00ff", &op, &root, &wl).is_err());
}

#[test]
fn dotdot_rejected() {
    let (_d, root, wl, table, token) = setup(allow(vec![GrantRule::FsVaultRead]));
    let op = json!({ "op": "read", "path": "../escape.md" });
    assert!(handle(&table, &token, &op, &root, &wl).is_err());
}

#[test]
fn absolute_rejected() {
    let (_d, root, wl, table, token) = setup(allow(vec![GrantRule::FsVaultRead]));
    let op = json!({ "op": "read", "path": "/etc/passwd" });
    assert!(handle(&table, &token, &op, &root, &wl).is_err());
}

#[test]
fn symlink_escape_rejected() {
    let (_d, root, wl, table, token) = setup(allow(vec![GrantRule::FsVaultRead]));
    // A symlink inside the vault that points OUT of the vault must not grant read-through.
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), b"top secret").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("link")).unwrap();
    let op = json!({ "op": "read", "path": "link/secret.txt" });
    assert!(handle(&table, &token, &op, &root, &wl).is_err());
}

#[test]
fn git_write_denied() {
    let (_d, root, wl, table, token) = setup(allow(vec![GrantRule::FsVaultWrite]));
    std::fs::create_dir(root.path().join(".git")).unwrap();
    let op = json!({ "op": "write", "path": ".git/config", "contents": "x" });
    assert!(handle(&table, &token, &op, &root, &wl).is_err());
}

#[test]
fn env_denied() {
    let (_d, root, wl, table, token) =
        setup(allow(vec![GrantRule::FsVaultWrite, GrantRule::FsVaultRead]));
    let write = json!({ "op": "write", "path": ".env", "contents": "SECRET=1" });
    assert!(handle(&table, &token, &write, &root, &wl).is_err());
    let read = json!({ "op": "read", "path": ".env" });
    assert!(handle(&table, &token, &read, &root, &wl).is_err());
}

#[test]
fn other_plugin_dir_denied() {
    // Grant even the broadest rules; the other-plugin-dir classifier denies before grants apply.
    let (_d, root, wl, table, token) = setup(allow(vec![
        GrantRule::FsAdapter { glob: "*".into() },
        GrantRule::FsVaultRead,
        GrantRule::FsVaultWrite,
    ]));
    std::fs::create_dir_all(root.path().join(".obsidian/plugins/other")).unwrap();
    let op = json!({ "op": "read", "path": ".obsidian/plugins/other/data.json" });
    assert!(handle(&table, &token, &op, &root, &wl).is_err());
}

#[test]
fn own_dir_allowed() {
    let grants = allow(vec![GrantRule::FsAdapter { glob: ".obsidian/plugins/demo/*".into() }]);
    let (_d, root, wl, table, token) = setup(grants);
    std::fs::create_dir_all(root.path().join(".obsidian/plugins/demo")).unwrap();
    let write = json!({ "op": "write", "path": ".obsidian/plugins/demo/data.json", "contents": "{\"k\":1}" });
    handle(&table, &token, &write, &root, &wl).expect("own-dir write allowed despite .obsidian deny");
    let read = json!({ "op": "read", "path": ".obsidian/plugins/demo/data.json" });
    let out = handle(&table, &token, &read, &root, &wl).unwrap();
    assert_eq!(out["contents"], "{\"k\":1}");
}

#[test]
fn write_goes_through_writelog() {
    let (_d, root, wl, table, token) = setup(allow(vec![GrantRule::FsVaultWrite]));
    let contents = "hello from a plugin";
    let op = json!({ "op": "write", "path": "note.md", "contents": contents });
    handle(&table, &token, &op, &root, &wl).unwrap();
    // The vault watcher looks up the vault-relative path + sha to drop its own-write echo (Pitfall 7).
    let sha = vault_fs::hex_sha256(contents.as_bytes());
    assert!(wl.matches("note.md", &sha), "plugin write must be recorded in the WriteLog");
    // And the bytes are actually on disk, written verbatim.
    assert_eq!(std::fs::read_to_string(root.path().join("note.md")).unwrap(), contents);
}

#[test]
fn symlink_to_dotenv_rejected() {
    // The resolved-path deny re-check (check_allowed_resolved) is what this proves — and what the
    // `neg_plugin_fs_escape` negative control removes. An innocuously-named symlink inside the vault
    // points at the vault's own `.env`: VaultPath::parse sees "notes.md" (fine), root.resolve
    // canonicalizes the target to <root>/.env which is INSIDE the vault (so NOT a path-escape), and
    // only check_allowed_resolved catches the `.env` deny on the canonical target.
    let (_d, root, wl, table, token) =
        setup(allow(vec![GrantRule::FsVaultRead, GrantRule::FsVaultWrite]));
    std::fs::write(root.path().join(".env"), b"SECRET=top-secret").unwrap();
    std::os::unix::fs::symlink(root.path().join(".env"), root.path().join("notes.md")).unwrap();
    let op = json!({ "op": "read", "path": "notes.md" });
    assert!(
        handle(&table, &token, &op, &root, &wl).is_err(),
        "a symlink whose canonical target is a denied file must be rejected by the resolved-path check"
    );
}

#[test]
fn ungranted_resource_denied() {
    // Empty grants: deny>allow with no allow rule => every effect denies (D-06).
    let (_d, root, wl, table, token) = setup(Grants::default());
    std::fs::write(root.path().join("a.md"), b"hi").unwrap();
    let op = json!({ "op": "read", "path": "a.md" });
    assert!(handle(&table, &token, &op, &root, &wl).is_err());
}
