use crate::write::TEMP_PREFIX;
use crate::{VaultError, VaultRoot};
use serde::Serialize;
use walkdir::WalkDir;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    Md,
    Canvas,
    Base,
    Other,
}

#[derive(Debug, Clone)]
pub struct VaultEntry {
    pub path: String,
    pub kind: EntryKind,
}

fn skipped(name: &str) -> bool {
    crate::deny::name_denied(name, crate::Access::Read)
}

pub fn list(root: &VaultRoot) -> Result<Vec<VaultEntry>, VaultError> {
    let mut out = Vec::new();
    let walker = WalkDir::new(root.path())
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !skipped(&e.file_name().to_string_lossy()));
    for e in walker {
        let e = e.map_err(|e| VaultError::Io(e.into()))?;
        if !e.file_type().is_file() {
            continue;
        }
        let rel = e.path().strip_prefix(root.path()).map_err(|_| VaultError::PathEscape)?;
        let path = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        let kind = match e.path().extension().and_then(|x| x.to_str()) {
            Some("md") => EntryKind::Md,
            Some("canvas") => EntryKind::Canvas,
            Some("base") => EntryKind::Base,
            _ => EntryKind::Other,
        };
        out.push(VaultEntry { path, kind });
    }
    Ok(out)
}

/// Remove stale temp files left by interrupted writes. Returns count removed.
pub fn sweep_temp_files(root: &VaultRoot) -> Result<usize, VaultError> {
    let mut n = 0;
    let walker = WalkDir::new(root.path())
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || e.file_name() != ".git");
    for e in walker.flatten() {
        if e.file_type().is_file() && e.file_name().to_string_lossy().starts_with(TEMP_PREFIX) {
            std::fs::remove_file(e.path())?;
            n += 1;
        }
    }
    Ok(n)
}
