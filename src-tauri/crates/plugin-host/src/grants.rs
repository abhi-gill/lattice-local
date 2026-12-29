//! The grant model and the **deny > allow** evaluator (D-05, D-06).
//!
//! Identity is the Rust-minted token (`token` module), never a JS-supplied id. `authorize` resolves
//! the token, then: unknown/revoked token => deny; any `deny` rule match => deny; else an `allow`
//! rule match => allow; otherwise (unknown / undeclared resource) => deny. A fresh install carries
//! only its manifest-declared minimum (`manifest::CuratedPlugin::declared_grants`); elevating beyond
//! that requires the native confirmation handled in 05-06 (`confirm` module).

use crate::confirm::{grant_prompt, Confirm};
use crate::token::{PluginId, TokenTable};
use crate::PluginError;
use serde::{Deserialize, Serialize};

/// A concrete effect a broker is about to perform, checked against the token's grants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resource {
    /// Read a note through the vault (`vault-fs`).
    FsVaultRead,
    /// Write a note through the vault (`vault-fs`).
    FsVaultWrite,
    /// Raw adapter path access, scoped by glob (the plugin's own dir is the usual carve-out).
    FsAdapter { path: String },
    /// A network request to `host` (brokered HTTP, D-07).
    NetHost { host: String },
    /// Run the allow-listed `git` binary (D-08).
    ExecGit,
    /// Read/write the clipboard.
    Clipboard,
    /// Open an external URL / file in the OS default handler.
    OpenExternal,
}

/// A rule in a grant list. Serializable so grants persist in app-data (Rust-only, D-06).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GrantRule {
    FsVaultRead,
    FsVaultWrite,
    /// Matches an adapter path by glob: `*` = any, a trailing `/*` = that dir and its descendants,
    /// a trailing `*` = prefix, otherwise an exact match.
    FsAdapter { glob: String },
    NetHost { host: String },
    ExecGit,
    Clipboard,
    OpenExternal,
}

impl GrantRule {
    /// Whether this rule covers `resource`.
    pub fn matches(&self, resource: &Resource) -> bool {
        match (self, resource) {
            (GrantRule::FsVaultRead, Resource::FsVaultRead) => true,
            (GrantRule::FsVaultWrite, Resource::FsVaultWrite) => true,
            (GrantRule::FsAdapter { glob }, Resource::FsAdapter { path }) => glob_match(glob, path),
            (GrantRule::NetHost { host: g }, Resource::NetHost { host: r }) => {
                g.eq_ignore_ascii_case(r)
            }
            (GrantRule::ExecGit, Resource::ExecGit) => true,
            (GrantRule::Clipboard, Resource::Clipboard) => true,
            (GrantRule::OpenExternal, Resource::OpenExternal) => true,
            _ => false,
        }
    }
}

/// A plugin's grant table. `deny` is evaluated before `allow` (deny wins). An empty table denies
/// everything (unknown resource = deny).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grants {
    #[serde(default)]
    pub allow: Vec<GrantRule>,
    #[serde(default)]
    pub deny: Vec<GrantRule>,
}

impl Grants {
    /// A pure deny>allow decision against an already-resolved grant set (no token lookup). Shared by
    /// `authorize` and usable by brokers that already hold the activation.
    pub fn permits(&self, resource: &Resource) -> bool {
        if self.deny.iter().any(|r| r.matches(resource)) {
            return false;
        }
        self.allow.iter().any(|r| r.matches(resource))
    }
}

/// Minimal glob: `*` (any), `prefix/*` (dir + descendants), `prefix*` (prefix), else exact.
fn glob_match(glob: &str, path: &str) -> bool {
    if glob == "*" {
        return true;
    }
    if let Some(prefix) = glob.strip_suffix("/*") {
        return path == prefix || path.starts_with(&format!("{prefix}/"));
    }
    if let Some(prefix) = glob.strip_suffix('*') {
        return path.starts_with(prefix);
    }
    glob == path
}

/// Persistence boundary for a plugin's grants (D-06: app-data, Rust-only — NEVER the vault, never a
/// plugin `data.json`). The app layer implements this over its KV store + the manifest declared
/// minimum; the crate stays storage-agnostic so the confirm/elevation logic is unit-testable.
pub trait GrantStore {
    /// The plugin's current effective grants: the persisted set if any, else the declared minimum.
    /// Never `None` — a fresh install reports exactly its manifest minimum (D-06).
    fn current(&self, id: &str) -> Grants;
    /// Persist `grants` as the plugin's new grant set. Called ONLY after the confirm gate passes.
    fn persist(&self, id: &str, grants: &Grants) -> Result<(), PluginError>;
}

/// The rules by which `new` would WIDEN `current`: allow rules not already held, PLUS deny rules that
/// `current` enforced and `new` drops (un-blocking a deny also widens access, deny>allow). An empty
/// result means `new` only narrows/holds — no confirmation needed (D-06).
fn widening_rules(current: &Grants, new: &Grants) -> Vec<GrantRule> {
    let mut out = Vec::new();
    for r in &new.allow {
        if !current.allow.contains(r) {
            out.push(r.clone());
        }
    }
    for r in &current.deny {
        if !new.deny.contains(r) {
            out.push(r.clone());
        }
    }
    out
}

/// Read a plugin's current grants (persisted, else the declared manifest minimum, D-06).
pub fn get_grants(store: &dyn GrantStore, id: &str) -> Grants {
    store.current(id)
}

/// Apply `new` to a plugin's grants behind the D-06 native-confirmation gate. If `new` widens the
/// current set (adds an allow rule or drops a deny), the change persists ONLY when `confirmer`
/// returns true; a declined confirm returns `Denied` and persists NOTHING — the webview can never
/// silently self-grant (D-01: in-realm JS is untrusted, so `confirmer` is a native OK/Cancel dialog).
/// Narrowing/revoking persists without a prompt. Elevated grants take effect on the plugin's next
/// activation (grants persist in app-data; a live token keeps its activation-time grants).
pub fn set_grants(
    store: &dyn GrantStore,
    confirmer: &dyn Confirm,
    id: &str,
    new: Grants,
) -> Result<Grants, PluginError> {
    let current = store.current(id);
    let widened = widening_rules(&current, &new);
    if !widened.is_empty() {
        let (title, body) = grant_prompt(id, &widened);
        if !confirmer.confirm(&title, &body) {
            return Err(PluginError::Denied);
        }
    }
    store.persist(id, &new)?;
    Ok(new)
}

/// The authoritative effect gate (D-05). Resolves `token` in `table`, then decides deny>allow.
/// Returns the authorized `PluginId` on allow; `PluginError::Denied` on any refusal (including an
/// unknown or revoked token, so a webview learns nothing from the error).
pub fn authorize(table: &TokenTable, token: &str, resource: &Resource) -> Result<PluginId, PluginError> {
    #[cfg(not(feature = "neg_plugin_trust_client_id"))]
    let activation = table.by_token(token).ok_or(PluginError::Denied)?;
    // NEGATIVE CONTROL (neg_plugin_trust_client_id, plan 05-21): trust the request-supplied identity
    // instead of the Rust-minted token (D-05). An unknown/revoked token is accepted as a fully-granted
    // activation — run-negative-controls.sh proves this makes `tests/grants.rs::unknown_token_denied`
    // FAIL. OFF by default; never shipped (audit-plugin-gate P7).
    #[cfg(feature = "neg_plugin_trust_client_id")]
    let activation = table.by_token(token).unwrap_or_else(|| crate::token::Activation {
        id: token.to_string(),
        grants: Grants {
            allow: vec![
                GrantRule::FsVaultRead,
                GrantRule::FsVaultWrite,
                GrantRule::ExecGit,
                GrantRule::Clipboard,
                GrantRule::OpenExternal,
            ],
            deny: vec![],
        },
        base_path: String::new(),
    });
    if activation.grants.permits(resource) {
        Ok(activation.id)
    } else {
        Err(PluginError::Denied)
    }
}
