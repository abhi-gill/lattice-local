//! Safe file-manipulation primitives: create (no clobber), mkdir, rename (no overwrite), trash.
//! Nothing here permanently deletes user data; trash goes through a `Trasher`.
use crate::deny::{check_allowed, check_allowed_resolved, Access};
use crate::write::TEMP_PREFIX;
use crate::{VaultError, VaultPath, VaultRoot};
use std::io::Write;
use std::path::{Path, PathBuf};

pub trait Trasher {
    fn trash(&self, abs: &Path) -> std::io::Result<()>;
}

/// Production trasher: the OS trash / recycle bin.
pub struct OsTrasher;

impl Trasher for OsTrasher {
    fn trash(&self, abs: &Path) -> std::io::Result<()> {
        trash::delete(abs).map_err(|e| std::io::Error::other(e.to_string()))
    }
}

/// Moves entries into a directory (tests, or a vault-local fallback).
pub struct DirTrasher {
    dir: PathBuf,
}

impl DirTrasher {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }
}

impl Trasher for DirTrasher {
    fn trash(&self, abs: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let name = abs.file_name().ok_or_else(|| std::io::Error::other("no file name"))?;
        let mut dest = self.dir.join(name);
        let mut i = 1u32;
        while dest.symlink_metadata().is_ok() {
            dest = self.dir.join(format!("{}.{i}", name.to_string_lossy()));
            i += 1;
        }
        std::fs::rename(abs, dest)
    }
}

fn guard(root: &VaultRoot, rel: &VaultPath) -> Result<PathBuf, VaultError> {
    check_allowed(rel, Access::Write)?;
    let abs = root.resolve(rel)?;
    check_allowed_resolved(root, &abs, Access::Write)?;
    if abs == root.path() {
        return Err(VaultError::PathEscape);
    }
    Ok(abs)
}

fn exists(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// Create a new file; never replaces an existing one. Parent must exist inside the vault.
pub fn create_note(root: &VaultRoot, rel: &VaultPath, text: &str) -> Result<(), VaultError> {
    let abs = guard(root, rel)?;
    if exists(&abs) {
        return Err(VaultError::Exists);
    }
    let dir = abs.parent().ok_or(VaultError::PathEscape)?;
    let mut tmp = tempfile::Builder::new().prefix(TEMP_PREFIX).tempfile_in(dir)?;
    tmp.write_all(text.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(&abs).map_err(|e| {
        if e.error.kind() == std::io::ErrorKind::AlreadyExists {
            VaultError::Exists
        } else {
            VaultError::Io(e.error)
        }
    })?;
    Ok(())
}

/// Create exactly one directory level.
pub fn create_dir(root: &VaultRoot, rel: &VaultPath) -> Result<(), VaultError> {
    let abs = guard(root, rel)?;
    match std::fs::create_dir(&abs) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(VaultError::Exists),
        Err(e) => Err(VaultError::Io(e)),
    }
}

/// Plain rename primitive (no link rewriting, L-08). Refuses to overwrite.
pub fn rename_entry(root: &VaultRoot, from: &VaultPath, to: &VaultPath) -> Result<(), VaultError> {
    let src = guard(root, from)?;
    let dst = guard(root, to)?;
    if !exists(&src) {
        return Err(VaultError::Io(std::io::Error::from(std::io::ErrorKind::NotFound)));
    }
    if exists(&dst) {
        return Err(VaultError::Exists);
    }
    if src.is_dir() && !src.is_symlink() {
        // Residual race: another process could create `dst` between the check and the rename.
        // std::fs::rename on a directory replaces only an empty directory; acceptable for MVP.
        std::fs::rename(&src, &dst)?;
    } else {
        // hard_link fails atomically if dst exists, so no overwrite is possible.
        match std::fs::hard_link(&src, &dst) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(VaultError::Exists),
            Err(e) => return Err(VaultError::Io(e)),
        }
        // rename step 2: drop the old name now that the new link exists (same inode, no data loss).
        std::fs::remove_file(&src)?;
    }
    Ok(())
}

/// Move an entry to the trash via `trasher`. Never unlinks.
pub fn trash_entry(root: &VaultRoot, rel: &VaultPath, trasher: &dyn Trasher) -> Result<(), VaultError> {
    let abs = guard(root, rel)?;
    if !exists(&abs) {
        return Err(VaultError::Io(std::io::Error::from(std::io::ErrorKind::NotFound)));
    }
    trasher.trash(&abs)?;
    Ok(())
}
