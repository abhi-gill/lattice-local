//! The curated manifest (D-12). The pinned set ships compiled INTO the app binary; a plugin's served
//! or installed `main.js` bytes are re-hashed against its pin before anything runs. A mismatch (or an
//! id not in this set) fails closed — the bytes never reach the webview (threat T-05-05-2).
//!
//! NOTE (D-12, confirmed by 05-03): the `sha256_main` pins are the OWNER'S INSTALLED-COPY hashes,
//! which legitimately differ from the GitHub release-asset hashes. Only `main.js` is hash-gated;
//! `manifest.json` / `styles.css` are supporting files and are not pinned (`None` here), matching
//! `scripts/fetch-plugin-fixtures.mjs`.

use crate::grants::{GrantRule, Grants};
use crate::PluginError;
use serde::{Deserialize, Serialize};

/// Honest per-plugin compatibility verdict (D-11 release bar: a recorded, tested status per plugin).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompatStatus {
    Works,
    Partial,
    Unsupported,
}

/// One pinned, curated plugin. `declared_grants` is the fresh-install MINIMUM (D-06); the host never
/// grants more than this without native confirmation.
#[derive(Debug, Clone)]
pub struct CuratedPlugin {
    pub id: &'static str,
    pub name: &'static str,
    pub version: &'static str,
    /// Strict sha256 pin of `main.js` (D-12). 64 lowercase hex chars.
    pub sha256_main: &'static str,
    /// Supporting files are not hash-gated under D-12; kept for a future tightening.
    pub sha256_manifest: Option<&'static str>,
    pub sha256_styles: Option<&'static str>,
    pub declared_grants: Grants,
    pub compat: CompatStatus,
}

/// The four curated, pinned plugins (D-12 locked-decisions table). Compiled into the binary; there is
/// no auto-update of plugin code — a different release (different sha) is "unverified, not loaded".
pub fn curated_set() -> Vec<CuratedPlugin> {
    vec![
        CuratedPlugin {
            id: "data-files-editor",
            name: "Data Files Editor",
            version: "1.4.0",
            sha256_main: "e30cf8dfb7a667ecbddce6e91e9da1d088b2f1b92b79920b74d25e7153acaca4",
            sha256_manifest: None,
            sha256_styles: None,
            // Walking skeleton: edits json/yaml/txt note files through the vault.
            declared_grants: Grants {
                allow: vec![GrantRule::FsVaultRead, GrantRule::FsVaultWrite],
                deny: vec![],
            },
            compat: CompatStatus::Works,
        },
        CuratedPlugin {
            id: "project-manager",
            name: "Project Manager",
            version: "2.5.2",
            sha256_main: "01923b1167cb6ddef60700b6f481a4dcdac16bb9884681b14d2fffcf096e69e0",
            sha256_manifest: None,
            sha256_styles: None,
            // Table/Gantt/kanban over vault notes; the local HTTP API is loud-unsupported (no net grant).
            declared_grants: Grants {
                allow: vec![GrantRule::FsVaultRead, GrantRule::FsVaultWrite],
                deny: vec![],
            },
            compat: CompatStatus::Partial,
        },
        CuratedPlugin {
            id: "obsidian-git",
            name: "Obsidian Git",
            version: "2.41.1",
            sha256_main: "5cf57c38e2ababa0dea270c73961f93eacba74799588d35f1053014f91f4ed9d",
            sha256_manifest: None,
            sha256_styles: None,
            // status/stage/commit/pull/push via the system git binary (D-08); git does its own net.
            declared_grants: Grants {
                allow: vec![GrantRule::FsVaultRead, GrantRule::FsVaultWrite, GrantRule::ExecGit],
                deny: vec![],
            },
            compat: CompatStatus::Partial,
        },
        CuratedPlugin {
            id: "obsidian-icon-folder",
            name: "Iconize",
            version: "2.14.7",
            sha256_main: "b68bcfd318d678892f671736e54396fd72414180736e58f164fb17a3f72a22e1",
            sha256_manifest: None,
            sha256_styles: None,
            // Own-dir adapter fs + icon-pack download hosts (explorer DOM facade deferred, D-10).
            declared_grants: Grants {
                allow: vec![
                    GrantRule::FsAdapter { glob: "obsidian-icon-folder/*".into() },
                    GrantRule::NetHost { host: "cdn.jsdelivr.net".into() },
                    GrantRule::NetHost { host: "api.github.com".into() },
                ],
                deny: vec![],
            },
            compat: CompatStatus::Partial,
        },
    ]
}

/// Look up a curated plugin by id.
pub fn find(id: &str) -> Option<CuratedPlugin> {
    curated_set().into_iter().find(|p| p.id == id)
}

/// Re-hash `bytes` and compare to the pinned sha256 (D-12). `Ok(())` only on an exact match; any
/// mismatch fails closed with `HashMismatch`. Reuses the hardened `vault_fs::hex_sha256` (D-07).
pub fn verify_bytes(bytes: &[u8], pinned: &str) -> Result<(), PluginError> {
    // NEGATIVE CONTROL (neg_plugin_skip_hash, plan 05-21): serve bytes WITHOUT the sha256 check — any
    // bytes pass. run-negative-controls.sh proves this makes `tests/manifest.rs::wrong_hash_rejected`
    // FAIL. OFF by default; never shipped (audit-plugin-gate P7).
    #[cfg(feature = "neg_plugin_skip_hash")]
    {
        let _ = (bytes, pinned);
        return Ok(());
    }
    #[cfg(not(feature = "neg_plugin_skip_hash"))]
    if vault_fs::hex_sha256(bytes) == pinned {
        Ok(())
    } else {
        Err(PluginError::HashMismatch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_accepts_matching_bytes() {
        // sha256("") — a fixed, well-known vector, so this does not depend on any curated artifact.
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert!(verify_bytes(b"", empty).is_ok());
    }

    #[test]
    fn verify_rejects_mismatching_bytes() {
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert!(matches!(verify_bytes(b"x", empty), Err(PluginError::HashMismatch)));
    }
}
