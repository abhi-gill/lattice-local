//! Native-confirmed grant elevation (D-06). A webview request can REQUEST a grant change, but only a
//! native confirmation (never JS) can WIDEN a plugin's grants: an accepted confirm persists the new
//! set, a declined confirm persists nothing, and narrowing/revoking needs no confirmation at all.
//! Backs the 05-18 grants UI + PLGN-06. Identity for the effect gate stays the Rust-minted token
//! (D-05): the "subsequent authorize" proof re-mints from the persisted set (grants take effect on
//! the plugin's next activation — honest model D-01).

use plugin_host::confirm::{grant_prompt, AutoConfirm};
use plugin_host::grants::{get_grants, set_grants, GrantRule, GrantStore, Grants};
use plugin_host::PluginError;
use std::sync::Mutex;

/// In-memory `GrantStore` seeded with a plugin's declared minimum; `current` falls back to it until
/// something is persisted (mirrors the app's KV-backed store, D-06).
struct MemStore {
    declared: Grants,
    saved: Mutex<Option<Grants>>,
}

impl MemStore {
    fn new(declared: Grants) -> Self {
        Self { declared, saved: Mutex::new(None) }
    }
}

impl GrantStore for MemStore {
    fn current(&self, _id: &str) -> Grants {
        self.saved.lock().unwrap().clone().unwrap_or_else(|| self.declared.clone())
    }
    fn persist(&self, _id: &str, grants: &Grants) -> Result<(), PluginError> {
        *self.saved.lock().unwrap() = Some(grants.clone());
        Ok(())
    }
}

fn read_only() -> Grants {
    Grants { allow: vec![GrantRule::FsVaultRead], deny: vec![] }
}

#[test]
fn get_returns_declared_minimum_for_fresh_activation() {
    let store = MemStore::new(read_only());
    assert_eq!(
        get_grants(&store, "data-files-editor"),
        read_only(),
        "a fresh install reports exactly its declared minimum (D-06)"
    );
}

#[test]
fn elevation_requires_confirm() {
    let store = MemStore::new(read_only());
    // Add FsVaultWrite (a new allow rule) with an ACCEPTING confirmer → persists.
    let elevated = Grants {
        allow: vec![GrantRule::FsVaultRead, GrantRule::FsVaultWrite],
        deny: vec![],
    };
    let out = set_grants(&store, &AutoConfirm(true), "data-files-editor", elevated.clone()).unwrap();
    assert_eq!(out, elevated);
    assert_eq!(
        get_grants(&store, "data-files-editor"),
        elevated,
        "an accepted native confirm persists the elevation (D-06)"
    );
}

#[test]
fn false_confirm_persists_nothing() {
    let store = MemStore::new(read_only());
    let elevated = Grants {
        allow: vec![GrantRule::FsVaultRead, GrantRule::FsVaultWrite],
        deny: vec![],
    };
    let err = set_grants(&store, &AutoConfirm(false), "data-files-editor", elevated).unwrap_err();
    assert!(matches!(err, PluginError::Denied), "a declined native confirm denies the elevation");
    assert_eq!(
        get_grants(&store, "data-files-editor"),
        read_only(),
        "a declined elevation changes NOTHING — the webview cannot self-grant (T-05-06-1)"
    );
}

#[test]
fn accepted_elevation_authorizes_on_reactivation() {
    use plugin_host::token::{Activation, TokenTable};
    use plugin_host::{authorize, Resource};

    let store = MemStore::new(read_only());
    let elevated = Grants {
        allow: vec![GrantRule::FsVaultRead, GrantRule::ExecGit],
        deny: vec![],
    };
    set_grants(&store, &AutoConfirm(true), "obsidian-git", elevated).unwrap();

    // Model the plugin's next activation: grants load from app-data, a token is minted with them.
    let table = TokenTable::new();
    let tok = table
        .mint(Activation {
            id: "obsidian-git".into(),
            grants: get_grants(&store, "obsidian-git"),
            base_path: "/tmp/obsidian-git".into(),
        })
        .into_string();

    // The broker effect gate now permits the newly-granted resource (deny>allow, D-05).
    assert_eq!(authorize(&table, &tok, &Resource::ExecGit).unwrap(), "obsidian-git");
    // ...and still denies anything that was never granted.
    assert!(matches!(
        authorize(&table, &tok, &Resource::Clipboard),
        Err(PluginError::Denied)
    ));
}

#[test]
fn narrowing_no_prompt() {
    // Seed a wide grant, then narrow it with a confirmer that WOULD reject — narrowing must persist
    // without ever consulting the confirmer.
    let store = MemStore::new(Grants {
        allow: vec![GrantRule::FsVaultRead, GrantRule::FsVaultWrite, GrantRule::ExecGit],
        deny: vec![],
    });
    let narrowed = Grants { allow: vec![GrantRule::FsVaultRead], deny: vec![] };
    let out = set_grants(&store, &AutoConfirm(false), "obsidian-git", narrowed.clone()).unwrap();
    assert_eq!(out, narrowed);
    assert_eq!(
        get_grants(&store, "obsidian-git"),
        narrowed,
        "revoking/narrowing a grant needs no confirmation (D-06)"
    );
}

#[test]
fn removing_a_deny_is_an_elevation() {
    // deny>allow: dropping a deny rule un-blocks an effect, so it is a widening → native-confirmed.
    let store = MemStore::new(Grants {
        allow: vec![GrantRule::FsVaultRead, GrantRule::FsVaultWrite],
        deny: vec![GrantRule::FsVaultWrite],
    });
    let unblocked = Grants {
        allow: vec![GrantRule::FsVaultRead, GrantRule::FsVaultWrite],
        deny: vec![],
    };
    assert!(
        matches!(
            set_grants(&store, &AutoConfirm(false), "x", unblocked.clone()).unwrap_err(),
            PluginError::Denied
        ),
        "un-blocking a deny without a native confirm is refused"
    );
    assert!(set_grants(&store, &AutoConfirm(true), "x", unblocked).is_ok());
}

#[test]
fn exec_git_prompt_discloses_arbitrary_code() {
    let (title, body) = grant_prompt("obsidian-git", &[GrantRule::ExecGit]);
    assert!(title.contains("obsidian-git"), "title names the plugin");
    assert!(
        body.to_lowercase().contains("arbitrary code"),
        "the exec.git prompt MUST disclose arbitrary code execution via git hooks/config (T-05-06-2, D-08)"
    );
    assert!(body.contains("git"));
}

#[test]
fn prompt_lists_each_added_resource_and_honest_model_line() {
    let (_title, body) = grant_prompt(
        "obsidian-icon-folder",
        &[GrantRule::FsVaultWrite, GrantRule::NetHost { host: "api.github.com".into() }],
    );
    assert!(body.contains("api.github.com"), "each added resource is listed in human terms");
    // Honest model (D-01): a grant limits a plugin's expected behavior; it is not a hostile-code defense.
    assert!(
        body.to_lowercase().contains("expected") && body.to_lowercase().contains("not a guarantee"),
        "the consent copy carries the honest-model line (D-01)"
    );
}
