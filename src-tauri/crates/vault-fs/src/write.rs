use crate::read::hex_sha256;
use crate::{check_allowed, check_allowed_resolved, Access, VaultError, VaultPath, VaultRoot};
use std::io::Write;
use std::path::Path;

pub const TEMP_PREFIX: &str = ".lattice-tmp-";

#[derive(Debug)]
pub struct WriteResult {
    pub sha256: String,
    pub wrote: bool,
}

pub fn write_note_verbatim(
    root: &VaultRoot,
    rel: &VaultPath,
    text: &str,
    base: &str,
) -> Result<WriteResult, VaultError> {
    check_allowed(rel, Access::Write)?;
    let abs = root.resolve(rel)?;
    check_allowed_resolved(root, &abs, Access::Write)?;
    let current = std::fs::read(&abs)?;
    let cur_hash = hex_sha256(&current);
    if cur_hash != base {
        return Err(VaultError::Conflict { current_hash: cur_hash });
    }
    if current == text.as_bytes() {
        return Ok(WriteResult { sha256: cur_hash, wrote: false });
    }
    atomic_write(&abs, text.as_bytes())?;
    Ok(WriteResult { sha256: hex_sha256(text.as_bytes()), wrote: true })
}

/// Same-dir hidden temp file, fsync, copy permissions, rename over target.
/// The temp file is removed automatically on any error (NamedTempFile drop).
pub fn atomic_write(target: &Path, bytes: &[u8]) -> Result<(), VaultError> {
    let dir = target.parent().ok_or(VaultError::PathEscape)?;
    let mut tmp = tempfile::Builder::new().prefix(TEMP_PREFIX).tempfile_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    if let Ok(meta) = std::fs::metadata(target) {
        std::fs::set_permissions(tmp.path(), meta.permissions())?;
    }
    tmp.persist(target).map_err(|e| VaultError::Io(e.error))?;
    Ok(())
}
