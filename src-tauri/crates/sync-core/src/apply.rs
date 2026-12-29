//! Path-validated, atomic application of a remote blob to the local vault (D-01, Pitfall 6).
//!
//! Every applied path is forced through the hardened `vault-fs` primitives BEFORE a single byte is
//! written: `VaultPath::parse` (no `..`/drive/NUL/backslash/absolute), `VaultRoot::resolve` (symlink
//! escape), `check_allowed_resolved` (deny-list: `.git`, `.env`, temp files). The write itself reuses
//! `vault_fs::atomic_write` verbatim — sync must NOT grow a second atomic-write path (Anti-pattern) —
//! and is recorded in the `WriteLog` so the `notify` watcher drops the echo and no sync loop forms.

use crate::error::SyncError;
use vault_fs::{atomic_write, check_allowed_resolved, hex_sha256, Access, VaultPath, VaultRoot, WriteLog};

/// Content hash (blake3 hex) of `bytes` — the currency the manifest's `content_hash`/`synced_hash`
/// columns and change-detect are keyed on. (Distinct from the `WriteLog`'s sha256, which matches the
/// watcher's own digest for echo suppression.)
pub fn content_hash_hex(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// Write remote `bytes` to vault-relative `rel`, atomically and path-safely, then record the write so
/// the watcher treats it as our own (D-01). Returns the blake3 content hash of the applied bytes so
/// the caller can set the file's `synced_hash` base (closing the self-trigger loop, Pattern 4).
///
/// Any path that is not provably inside the vault root is rejected with `sync/path_escape` and
/// **nothing is written** (T-03-08-1).
pub fn apply_remote(
    root: &VaultRoot,
    write_log: &WriteLog,
    rel: &str,
    bytes: &[u8],
) -> Result<String, SyncError> {
    // 1. Structural validation first — rejects `..`, absolute, drive-letter, NUL, backslash paths
    //    before any filesystem access at all (so `../escape.md` never touches disk).
    let vp = VaultPath::parse(rel).map_err(|_| SyncError::PathEscape)?;

    // 2. Parent dirs may not exist yet for a freshly-synced nested note (e.g. `Daily/2026-10-26.md`).
    //    Creating them is safe now: the path is already proven `..`-free and vault-relative.
    let joined = root.path().join(vp.as_path());
    if let Some(parent) = joined.parent() {
        std::fs::create_dir_all(parent).map_err(|_| SyncError::Storage)?;
    }

    // 3. Canonicalize + re-check: catches a symlink whose parent escapes the root, and the deny-list
    //    on the resolved path — BOTH before the write (Pitfall 6).
    let abs = root.resolve(&vp).map_err(|_| SyncError::PathEscape)?;
    check_allowed_resolved(root, &abs, Access::Write).map_err(|_| SyncError::PathEscape)?;

    // 4. Reuse the hardened atomic write verbatim (temp + fsync + rename; NO bespoke second path).
    atomic_write(&abs, bytes).map_err(|_| SyncError::Storage)?;

    // 5. Record the write (sha256, the watcher's digest) so the echo is dropped — no self-trigger.
    write_log.record(rel, &hex_sha256(bytes));

    Ok(content_hash_hex(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vault_fs::VaultRoot;

    fn vault() -> (tempfile::TempDir, VaultRoot) {
        let dir = tempfile::tempdir().unwrap();
        let root = VaultRoot::new(dir.path()).unwrap();
        (dir, root)
    }

    #[test]
    fn applies_nested_note_atomically_and_records_the_write() {
        let (_dir, root) = vault();
        let log = WriteLog::new();
        let bytes = b"# 2026-10-26\n\n- [ ] ship\n";

        let returned = apply_remote(&root, &log, "Daily/2026-10-26.md", bytes).unwrap();

        // File landed byte-exact at the nested path.
        let on_disk = std::fs::read(root.path().join("Daily/2026-10-26.md")).unwrap();
        assert_eq!(on_disk, bytes);
        // Returned hash is the blake3 content hash (the manifest's synced_hash currency).
        assert_eq!(returned, content_hash_hex(bytes));
        // WriteLog carries the sha256 of exactly what we wrote → watcher drops the echo (D-01).
        assert!(log.matches("Daily/2026-10-26.md", &hex_sha256(bytes)));
    }

    #[test]
    fn rejects_parent_escape_and_never_writes() {
        let (_dir, root) = vault();
        let log = WriteLog::new();

        let err = apply_remote(&root, &log, "../escape.md", b"owned").unwrap_err();
        assert_eq!(err, SyncError::PathEscape);
        assert_eq!(err.code(), "sync/path_escape");

        // Nothing was written anywhere beside the root, and the WriteLog stayed empty.
        assert!(!root.path().join("../escape.md").exists());
        assert!(!log.has_entry("../escape.md"));
    }

    #[test]
    fn rejects_denylisted_dotgit_path() {
        let (_dir, root) = vault();
        let log = WriteLog::new();
        // `.git/...` is structurally valid but deny-listed → rejected before any write.
        let err = apply_remote(&root, &log, ".git/config", b"[core]\n").unwrap_err();
        assert_eq!(err, SyncError::PathEscape);
        assert!(!root.path().join(".git/config").exists());
    }

    #[test]
    fn overwrites_existing_file_verbatim() {
        let (_dir, root) = vault();
        let log = WriteLog::new();
        apply_remote(&root, &log, "Note.md", b"v1").unwrap();
        let h = apply_remote(&root, &log, "Note.md", b"v2 longer content").unwrap();
        assert_eq!(std::fs::read(root.path().join("Note.md")).unwrap(), b"v2 longer content");
        assert_eq!(h, content_hash_hex(b"v2 longer content"));
    }
}
