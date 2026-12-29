//! App-level `PluginHost` managed state (Phase 5, plan 05-05). Wires the `plugin-host` crate's token
//! table + curated manifest into the Tauri app and owns `list` / `install` / `activate` /
//! `deactivate`. All privileged decisions (hash verify, token mint, grant snapshot) live in the
//! crate; this layer only adapts them to app state (`KvStore`, `VaultRoot`) and the wire DTOs.
//!
//! Persistence (D-06): per-plugin flags/grants live in the app-data KV (Rust-only), keyed
//! `plugin:<id>:<field>`, NEVER in the vault and NEVER in a plugin `data.json`. The per-activation
//! token is NEVER persisted (D-05) and is registered with the redaction registry so it can never
//! surface in a log line.

use crate::commands::plugins::{Activation, Grants as WireGrants, PluginSummary};
use crate::error::AppError;
use crate::kv::KvStore;
use plugin_host::grants::{GrantRule, GrantStore, Grants};
use plugin_host::token::Activation as HostActivation;
use plugin_host::{curated_set, manifest, verify_bytes, CompatStatus, PluginError, TokenTable};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use vault_fs::VaultRoot;

/// Managed plugin host: the live token table + the redaction registry (so minted tokens are scrubbed
/// from logs) + the per-token exec child tracker (05-09). Grants/flags are read through the passed-in
/// `KvStore`.
pub struct PluginHost {
    pub table: TokenTable,
    /// Live `plugin_exec` git children, tracked per token. Shared (`Arc`) so the `plugin_exec`
    /// command and `deactivate` both reach it; dropped on app exit (children die via kill-on-drop).
    pub children: Arc<plugin_host::exec::ChildTracker>,
    registry: redact::Registry,
}

impl PluginHost {
    pub fn new(registry: redact::Registry) -> Self {
        Self {
            table: TokenTable::new(),
            children: Arc::new(plugin_host::exec::ChildTracker::new()),
            registry,
        }
    }

    /// Curated set + per-plugin install/activation state + honest compat status.
    pub fn list(&self, kv: &KvStore) -> Vec<PluginSummary> {
        curated_set().iter().map(|p| self.summary(kv, p.id, p.name, p.version, p.compat)).collect()
    }

    /// Adopt `<vault>/.obsidian/plugins/<id>/` after verifying `main.js` against the pin (D-12). A
    /// missing or tampered artifact fails closed — the plugin is NOT marked installed.
    pub fn install(&self, kv: &KvStore, vault: &VaultRoot, id: &str) -> Result<PluginSummary, AppError> {
        let plugin = manifest::find(id).ok_or(PluginError::UnknownPlugin)?;
        let bytes = read_main(vault, id)?;
        verify_bytes(&bytes, plugin.sha256_main)?; // HashMismatch => fail closed, not installed
        kv.set(&flag_key(id, "installed"), "true")?;
        kv.set(&flag_key(id, "disabled"), "false")?;
        Ok(self.summary(kv, plugin.id, plugin.name, plugin.version, plugin.compat))
    }

    /// Verify hashes, mint a per-activation token, load persisted grants (fresh install = the
    /// manifest-declared minimum only, D-06), and return `{token, grants, basePath}`.
    pub fn activate(&self, kv: &KvStore, vault: &VaultRoot, id: &str) -> Result<Activation, AppError> {
        let plugin = manifest::find(id).ok_or(PluginError::UnknownPlugin)?;
        let bytes = read_main(vault, id)?;
        verify_bytes(&bytes, plugin.sha256_main)?; // never activate tampered/unpinned bytes (D-12)
        let grants = self.load_grants(kv, id).unwrap_or_else(|| plugin.declared_grants.clone());
        let base = plugin_base(vault, id);
        Ok(self.mint_activation(kv, id, &base, grants))
    }

    /// Kill-switch (PLGN-07, kill-switch design step 2; threat T-05-19-3). The ordering is
    /// load-bearing and MUST stay:
    ///   1. persist `disabled:true` FIRST — so a crash anywhere later in the kill still leaves the
    ///      plugin disabled on the next launch (the boot gate reads this, 05-19 `safe_mode`);
    ///   2. revoke every token bound to `id` — after this `TokenTable::by_token` returns `None`, so
    ///      EVERY brokered call (`plugin_fs`/`plugin_data`/`plugin_exec`/`plugin_http`) fails
    ///      immediately (unknown/revoked token = deny, D-05);
    ///   3. kill any tracked git children (05-09 `ChildTracker::kill_id`, threat T-05-09-4).
    ///
    /// Idempotent: a second call re-persists the same flag and both revoke/kill are no-ops.
    pub fn deactivate(&self, kv: &KvStore, id: &str) -> Result<(), AppError> {
        kv.set(&flag_key(id, "disabled"), "true")?; // durable first (crash-safe)
        self.table.revoke_id(id);
        // Kill any git children the plugin still has running (05-09, threat T-05-09-4). Idempotent.
        self.children.kill_id(id);
        Ok(())
    }

    /// Current persisted grants for `id`, or the declared manifest minimum for a fresh install
    /// (D-06). Reads app-data only — never the vault, never a plugin `data.json`.
    pub fn get_grants(&self, kv: &KvStore, id: &str) -> Result<WireGrants, AppError> {
        let plugin = manifest::find(id).ok_or(PluginError::UnknownPlugin)?;
        let store = KvGrantStore { kv, declared: plugin.declared_grants };
        Ok(grants_to_wire(&plugin_host::grants::get_grants(&store, id)))
    }

    /// Native-confirmed grant elevation (D-06). `new` persists only if it does not widen the current
    /// set, or the native `confirmer` approves the widening; a declined confirm returns `Denied` and
    /// changes nothing — a webview (even a compromised one) can never silently self-grant (D-01).
    /// Elevated grants take effect on the plugin's next activation (grants persist in app-data; a
    /// live token keeps its activation-time grants). An unknown grant string is rejected (D-05).
    pub fn set_grants(
        &self,
        kv: &KvStore,
        confirmer: &dyn plugin_host::confirm::Confirm,
        id: &str,
        new: WireGrants,
    ) -> Result<WireGrants, AppError> {
        let plugin = manifest::find(id).ok_or(PluginError::UnknownPlugin)?;
        let new = wire_to_grants(&new)?;
        let store = KvGrantStore { kv, declared: plugin.declared_grants };
        let saved = plugin_host::grants::set_grants(&store, confirmer, id, new)?;
        Ok(grants_to_wire(&saved))
    }

    /// Mint a token for an adopted plugin and build the wire activation. Separated so it is unit
    /// testable without a real curated artifact on disk.
    pub(crate) fn mint_activation(
        &self,
        kv: &KvStore,
        id: &str,
        base: &Path,
        grants: Grants,
    ) -> Activation {
        let base_path = base.to_string_lossy().into_owned();
        let host_act = HostActivation {
            id: id.to_string(),
            grants: grants.clone(),
            base_path: base_path.clone(),
        };
        let token = self.table.mint(host_act);
        // Register the secret so the log redactor scrubs it; the value is never persisted (D-05).
        self.registry.register(token.as_str());
        let _ = kv.set(&flag_key(id, "disabled"), "false");
        Activation { token: token.into_string(), grants: grants_to_wire(&grants), base_path }
    }

    fn load_grants(&self, kv: &KvStore, id: &str) -> Option<Grants> {
        let raw = kv.get(&flag_key(id, "grants")).ok().flatten()?;
        serde_json::from_str(&raw).ok()
    }

    fn summary(
        &self,
        kv: &KvStore,
        id: &str,
        name: &str,
        version: &str,
        compat: CompatStatus,
    ) -> PluginSummary {
        let installed = kv.get(&flag_key(id, "installed")).ok().flatten().as_deref() == Some("true");
        PluginSummary {
            id: id.to_string(),
            name: name.to_string(),
            version: version.to_string(),
            installed,
            active: self.table.has_id(id),
            compat: compat_str(compat).to_string(),
        }
    }
}

/// `plugin:<id>:<field>` — the app-data KV key namespace for plugin state (D-06). Ids are curated
/// (lowercase, `-`), so the key satisfies the KV key grammar.
fn flag_key(id: &str, field: &str) -> String {
    format!("plugin:{id}:{field}")
}

fn plugin_base(vault: &VaultRoot, id: &str) -> PathBuf {
    vault.path().join(".obsidian").join("plugins").join(id)
}

fn read_main(vault: &VaultRoot, id: &str) -> Result<Vec<u8>, AppError> {
    std::fs::read(plugin_base(vault, id).join("main.js"))
        .map_err(|_| AppError::from(PluginError::Invalid("artifact not found")))
}

fn compat_str(c: CompatStatus) -> &'static str {
    match c {
        CompatStatus::Works => "works",
        CompatStatus::Partial => "partial",
        CompatStatus::Unsupported => "unsupported",
    }
}

/// Map a crate grant rule to its stable wire string (the webview shim reads these for its consent UX).
fn rule_to_wire(r: &GrantRule) -> String {
    match r {
        GrantRule::FsVaultRead => "fs.vault:read".to_string(),
        GrantRule::FsVaultWrite => "fs.vault:write".to_string(),
        GrantRule::FsAdapter { glob } => format!("fs.adapter:{glob}"),
        GrantRule::NetHost { host } => format!("net.host:{host}"),
        GrantRule::ExecGit => "exec.git".to_string(),
        GrantRule::Clipboard => "clipboard".to_string(),
        GrantRule::OpenExternal => "open_external".to_string(),
    }
}

fn grants_to_wire(g: &Grants) -> WireGrants {
    WireGrants {
        allow: g.allow.iter().map(rule_to_wire).collect(),
        deny: g.deny.iter().map(rule_to_wire).collect(),
    }
}

/// Parse a wire grant string back to a crate `GrantRule` (the exact inverse of `rule_to_wire`). An
/// unknown shape returns `None` so the whole set is rejected — unknown resource = deny (D-05).
fn wire_to_rule(s: &str) -> Option<GrantRule> {
    match s {
        "fs.vault:read" => Some(GrantRule::FsVaultRead),
        "fs.vault:write" => Some(GrantRule::FsVaultWrite),
        "exec.git" => Some(GrantRule::ExecGit),
        "clipboard" => Some(GrantRule::Clipboard),
        "open_external" => Some(GrantRule::OpenExternal),
        _ => {
            if let Some(glob) = s.strip_prefix("fs.adapter:") {
                Some(GrantRule::FsAdapter { glob: glob.to_string() })
            } else {
                s.strip_prefix("net.host:").map(|host| GrantRule::NetHost { host: host.to_string() })
            }
        }
    }
}

/// Decode a webview-supplied wire grant table into the crate model. Any unrecognized resource string
/// fails closed with `Invalid` rather than being silently dropped (D-05).
fn wire_to_grants(w: &WireGrants) -> Result<Grants, AppError> {
    let allow = w
        .allow
        .iter()
        .map(|s| wire_to_rule(s))
        .collect::<Option<Vec<_>>>()
        .ok_or(PluginError::Invalid("grant"))?;
    let deny = w
        .deny
        .iter()
        .map(|s| wire_to_rule(s))
        .collect::<Option<Vec<_>>>()
        .ok_or(PluginError::Invalid("grant"))?;
    Ok(Grants { allow, deny })
}

/// `GrantStore` over the app-data KV (D-06: Rust-only). `current` falls back to the plugin's declared
/// manifest minimum when nothing is persisted yet (a fresh install), keyed `plugin:<id>:grants`.
struct KvGrantStore<'a> {
    kv: &'a KvStore,
    declared: Grants,
}

impl GrantStore for KvGrantStore<'_> {
    fn current(&self, id: &str) -> Grants {
        self.kv
            .get(&flag_key(id, "grants"))
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_else(|| self.declared.clone())
    }

    fn persist(&self, id: &str, grants: &Grants) -> Result<(), PluginError> {
        let json = serde_json::to_string(grants).map_err(|_| PluginError::Invalid("grants"))?;
        self.kv
            .set(&flag_key(id, "grants"), &json)
            .map_err(|_| PluginError::Io("kv".to_string()))
    }
}

/// Native confirmation handle for grant elevation (D-06). Wraps the app's native dialog behind the
/// crate's `Confirm` trait so 05-06 (`plugin_grants_set`) can drive it without re-implementing it.
pub struct PluginConfirmer(pub Arc<dyn plugin_host::confirm::Confirm>);

/// Blocking native OK/Cancel dialog (Rust-only; the webview has no dialog permission).
pub struct NativePluginConfirmer(pub tauri::AppHandle);

impl plugin_host::confirm::Confirm for NativePluginConfirmer {
    fn confirm(&self, title: &str, message: &str) -> bool {
        use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
        self.0
            .dialog()
            .message(message)
            .title(title)
            .buttons(MessageDialogButtons::OkCancel)
            .blocking_show()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> PluginHost {
        PluginHost::new(redact::Registry::new())
    }

    fn kv() -> (tempfile::TempDir, KvStore) {
        let d = tempfile::tempdir().unwrap();
        let s = KvStore::open(d.path()).unwrap();
        (d, s)
    }

    fn vault_with(id: &str, main: &[u8]) -> (tempfile::TempDir, VaultRoot) {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join(".obsidian").join("plugins").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.js"), main).unwrap();
        let root = VaultRoot::new(d.path()).unwrap();
        (d, root)
    }

    #[test]
    fn list_reports_the_curated_four_with_compat() {
        let h = host();
        let (_d, kv) = kv();
        let list = h.list(&kv);
        assert_eq!(list.len(), 4);
        assert!(list.iter().all(|p| !p.installed && !p.active));
        let git = list.iter().find(|p| p.id == "obsidian-git").unwrap();
        assert_eq!(git.compat, "partial");
        let dfe = list.iter().find(|p| p.id == "data-files-editor").unwrap();
        assert_eq!(dfe.compat, "works");
    }

    #[test]
    fn install_rejects_a_mismatching_artifact() {
        let h = host();
        let (_d, kv) = kv();
        let (_vd, vault) = vault_with("data-files-editor", b"// not the pinned bytes");
        let err = h.install(&kv, &vault, "data-files-editor").unwrap_err();
        // Fail closed (D-12): the plugin is never marked installed.
        assert!(matches!(err, AppError::Plugin(_)));
        assert!(!h.list(&kv).iter().find(|p| p.id == "data-files-editor").unwrap().installed);
    }

    #[test]
    fn install_rejects_an_unknown_id() {
        let h = host();
        let (_d, kv) = kv();
        let (_vd, vault) = vault_with("data-files-editor", b"x");
        assert!(h.install(&kv, &vault, "not-curated").is_err());
    }

    #[test]
    fn mint_activation_returns_token_shape_and_declared_minimum() {
        let h = host();
        let (_d, kv) = kv();
        let declared = manifest::find("obsidian-git").unwrap().declared_grants;
        let act = h.mint_activation(&kv, "obsidian-git", Path::new("/tmp/obsidian-git"), declared.clone());
        assert_eq!(act.token.len(), 64, "token is 32 bytes = 64 hex (D-05)");
        assert!(act.token.bytes().all(|b| b.is_ascii_hexdigit()));
        // Fresh activation grants exactly the declared minimum, mapped to wire strings.
        assert_eq!(act.grants, grants_to_wire(&declared));
        assert!(act.grants.allow.contains(&"exec.git".to_string()));
        assert!(h.table.has_id("obsidian-git"));
    }

    #[test]
    fn deactivate_revokes_token_and_persists_disabled() {
        let h = host();
        let (_d, kv) = kv();
        let act =
            h.mint_activation(&kv, "obsidian-git", Path::new("/tmp/obsidian-git"), Grants::default());
        assert!(h.table.is_active(&act.token));
        h.deactivate(&kv, "obsidian-git").unwrap();
        assert!(!h.table.is_active(&act.token), "token must be unknown after deactivate");
        assert_eq!(kv.get("plugin:obsidian-git:disabled").unwrap().as_deref(), Some("true"));
        // Idempotent.
        assert!(h.deactivate(&kv, "obsidian-git").is_ok());
    }

    #[test]
    fn deactivate_denies_every_subsequent_broker_call() {
        // PLGN-07 / threat T-05-19-3: after the kill, the token must no longer resolve, so every
        // broker (`plugin_fs`/`data`/`exec`/`http`) denies — they all gate on `by_token` (D-05).
        let h = host();
        let (_d, kv) = kv();
        let act =
            h.mint_activation(&kv, "obsidian-git", Path::new("/tmp/obsidian-git"), Grants::default());
        // Before the kill a broker would authorize: the token resolves to its activation.
        assert!(h.table.by_token(&act.token).is_some(), "live token must resolve pre-kill");
        h.deactivate(&kv, "obsidian-git").unwrap();
        // After the kill the token is unknown -> `authorize` upstream returns Denied for every op.
        assert!(h.table.by_token(&act.token).is_none(), "revoked token must deny all brokered calls");
        // And the disable is durable (persisted BEFORE the revoke, so a crash mid-kill still sticks).
        assert_eq!(kv.get("plugin:obsidian-git:disabled").unwrap().as_deref(), Some("true"));
    }
}
