use crate::VaultError;
use std::path::{Component, Path, PathBuf};

/// Canonical root of the currently opened vault.
#[derive(Debug, Clone)]
pub struct VaultRoot(PathBuf);

/// Validated vault-relative path (no absolute, no `..`, no NUL, no drive forms).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultPath(PathBuf);

impl VaultPath {
    pub fn parse(s: &str) -> Result<Self, VaultError> {
        if s.is_empty() || s.contains('\0') || s.contains('\\') || s.starts_with('/') {
            return Err(VaultError::PathEscape);
        }
        let mut out = PathBuf::new();
        for c in Path::new(s).components() {
            match c {
                Component::Normal(p) => {
                    if p.to_string_lossy().contains(':') {
                        return Err(VaultError::PathEscape);
                    }
                    out.push(p)
                }
                Component::CurDir => {}
                _ => return Err(VaultError::PathEscape),
            }
        }
        if out.as_os_str().is_empty() {
            return Err(VaultError::PathEscape);
        }
        Ok(VaultPath(out))
    }

    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl VaultRoot {
    pub fn new(p: impl AsRef<Path>) -> Result<Self, VaultError> {
        let c = std::fs::canonicalize(p)?;
        if !c.is_dir() {
            return Err(VaultError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "vault root is not a directory",
            )));
        }
        Ok(VaultRoot(c))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Resolve to an absolute path, verifying no escape via symlinks.
    pub fn resolve(&self, rel: &VaultPath) -> Result<PathBuf, VaultError> {
        let joined = self.0.join(rel.as_path());
        let parent = joined.parent().ok_or(VaultError::PathEscape)?;
        let cparent = std::fs::canonicalize(parent)?;
        if !cparent.starts_with(&self.0) {
            return Err(VaultError::PathEscape);
        }
        let name = joined.file_name().ok_or(VaultError::PathEscape)?;
        let target = cparent.join(name);
        if target.symlink_metadata().is_ok() {
            let ct = std::fs::canonicalize(&target)?;
            if !ct.starts_with(&self.0) {
                return Err(VaultError::PathEscape);
            }
        }
        Ok(target)
    }
}
