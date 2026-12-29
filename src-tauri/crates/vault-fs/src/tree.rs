use crate::deny::{name_denied, Access};
use crate::{EntryKind, VaultError, VaultRoot};
use serde::Serialize;
use std::cmp::Ordering;
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeEntry {
    pub path: String,
    pub is_dir: bool,
    pub kind: EntryKind,
    pub mtime_ms: i64,
    pub size: u64,
}

fn hidden(name: &str) -> bool {
    name.starts_with('.') || name_denied(name, Access::Read)
}

fn mtime_ms(t: std::io::Result<std::time::SystemTime>) -> i64 {
    match t {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_millis() as i64,
            Err(e) => -(e.duration().as_millis() as i64),
        },
        Err(_) => 0,
    }
}

/// Directory tree with stat info. Never reads file contents; skips dotfiles and symlinks.
/// Depth-first, folders before files, names case-insensitive.
pub fn tree(root: &VaultRoot) -> Result<Vec<TreeEntry>, VaultError> {
    let walker = WalkDir::new(root.path())
        .follow_links(false)
        .sort_by(|a, b| {
            let (ad, bd) = (a.file_type().is_dir(), b.file_type().is_dir());
            bd.cmp(&ad).then_with(|| {
                let (an, bn) = (a.file_name().to_string_lossy().to_lowercase(), b.file_name().to_string_lossy().to_lowercase());
                match an.cmp(&bn) {
                    Ordering::Equal => a.file_name().cmp(b.file_name()),
                    o => o,
                }
            })
        })
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || (!hidden(&e.file_name().to_string_lossy()) && !e.path_is_symlink()));
    let mut out = Vec::new();
    for e in walker {
        let e = e.map_err(|e| VaultError::Io(e.into()))?;
        if e.depth() == 0 {
            continue;
        }
        let is_dir = e.file_type().is_dir();
        if !is_dir && !e.file_type().is_file() {
            continue;
        }
        let rel = e.path().strip_prefix(root.path()).map_err(|_| VaultError::PathEscape)?;
        let path = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        let md = e.metadata().map_err(|e| VaultError::Io(e.into()))?;
        let kind = if is_dir {
            EntryKind::Other
        } else {
            match e.path().extension().and_then(|x| x.to_str()) {
                Some("md") => EntryKind::Md,
                Some("canvas") => EntryKind::Canvas,
                Some("base") => EntryKind::Base,
                _ => EntryKind::Other,
            }
        };
        out.push(TreeEntry { path, is_dir, kind, mtime_ms: mtime_ms(md.modified()), size: if is_dir { 0 } else { md.len() } });
    }
    Ok(out)
}
