//! The deny>allow grant evaluator (D-05): unknown/revoked token denies, deny beats allow, and an
//! undeclared (unknown) resource denies.

use plugin_host::grants::{GrantRule, Grants, Resource};
use plugin_host::token::{Activation, TokenTable};
use plugin_host::{authorize, PluginError};

fn table_with(grants: Grants) -> (TokenTable, String) {
    let table = TokenTable::new();
    let tok = table
        .mint(Activation { id: "demo".into(), grants, base_path: "/tmp/demo".into() })
        .into_string();
    (table, tok)
}

#[test]
fn deny_beats_allow() {
    // The SAME resource appears in both allow and deny — deny must win (D-05).
    let grants = Grants {
        allow: vec![GrantRule::FsVaultWrite],
        deny: vec![GrantRule::FsVaultWrite],
    };
    let (table, tok) = table_with(grants);
    assert!(matches!(authorize(&table, &tok, &Resource::FsVaultWrite), Err(PluginError::Denied)));
}

#[test]
fn allow_without_deny_is_permitted() {
    let grants = Grants { allow: vec![GrantRule::FsVaultRead], deny: vec![] };
    let (table, tok) = table_with(grants);
    assert_eq!(authorize(&table, &tok, &Resource::FsVaultRead).unwrap(), "demo");
}

#[test]
fn unknown_token_denied() {
    let table = TokenTable::new();
    assert!(matches!(
        authorize(&table, "not-a-real-token", &Resource::FsVaultRead),
        Err(PluginError::Denied)
    ));
}

#[test]
fn revoked_token_denied() {
    let grants = Grants { allow: vec![GrantRule::FsVaultRead], deny: vec![] };
    let (table, tok) = table_with(grants);
    assert!(authorize(&table, &tok, &Resource::FsVaultRead).is_ok());
    table.revoke(&tok);
    assert!(matches!(authorize(&table, &tok, &Resource::FsVaultRead), Err(PluginError::Denied)));
}

#[test]
fn unknown_resource_denied() {
    // The plugin only has FsVaultRead; any other (undeclared) resource = deny by default.
    let grants = Grants { allow: vec![GrantRule::FsVaultRead], deny: vec![] };
    let (table, tok) = table_with(grants);
    assert!(matches!(authorize(&table, &tok, &Resource::FsVaultWrite), Err(PluginError::Denied)));
    assert!(matches!(authorize(&table, &tok, &Resource::ExecGit), Err(PluginError::Denied)));
    assert!(matches!(
        authorize(&table, &tok, &Resource::NetHost { host: "example.com".into() }),
        Err(PluginError::Denied)
    ));
}

#[test]
fn adapter_glob_scopes_to_own_dir() {
    let grants = Grants {
        allow: vec![GrantRule::FsAdapter { glob: "obsidian-icon-folder/*".into() }],
        deny: vec![],
    };
    let (table, tok) = table_with(grants);
    assert!(authorize(
        &table,
        &tok,
        &Resource::FsAdapter { path: "obsidian-icon-folder/icons/x.svg".into() }
    )
    .is_ok());
    // A sibling plugin's dir is NOT covered.
    assert!(matches!(
        authorize(&table, &tok, &Resource::FsAdapter { path: "obsidian-git/main.js".into() }),
        Err(PluginError::Denied)
    ));
}
