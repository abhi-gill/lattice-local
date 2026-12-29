//! Deny-list for every vault-fs path operation (L-01, L-09). Case-insensitive because macOS
//! volumes are; also re-checked on the canonical target so symlinks cannot bypass it.
use crate::write::TEMP_PREFIX;
use crate::{VaultError, VaultPath, VaultRoot};
use std::path::{Component, Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

/// True when a single path component name is denied for the given access.
pub(crate) fn name_denied(name: &str, access: Access) -> bool {
    let n = name.to_ascii_lowercase();
    n == ".git"
        || n == ".env"
        || n.starts_with(".env.")
        || n.starts_with(&TEMP_PREFIX.to_ascii_lowercase())
        || (access == Access::Write && n == ".obsidian")
}

fn components_ok(p: &Path, access: Access) -> Result<(), VaultError> {
    for c in p.components() {
        if let Component::Normal(s) = c {
            if name_denied(&s.to_string_lossy(), access) {
                return Err(VaultError::Denied);
            }
        }
    }
    Ok(())
}

pub fn check_allowed(rel: &VaultPath, access: Access) -> Result<(), VaultError> {
    components_ok(rel.as_path(), access)
}

/// Re-run the component check on a resolved absolute path (symlink bypass, L-09).
/// If the path exists it is canonicalized first so a link to `.env` is caught.
pub fn check_allowed_resolved(root: &VaultRoot, abs: &Path, access: Access) -> Result<(), VaultError> {
    let canon = std::fs::canonicalize(abs).unwrap_or_else(|_| abs.to_path_buf());
    let rel = canon.strip_prefix(root.path()).map_err(|_| VaultError::PathEscape)?;
    components_ok(rel, access)
}
