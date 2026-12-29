//! Byte-exact conflict copies (SYNC-02, D-14, 03-RESEARCH Pattern 3) — the lossless resolution of a
//! concurrent version-vector edit.
//!
//! The invariant: when per-device version vectors detect a *concurrent* edit (neither dominates), the
//! local primary file is **never opened for write**. The *remote* bytes are written to a sibling copy
//! named via the shared [`crate::naming`] contract (`Note (conflict <device> <ts>).md`) through the
//! hardened `vault-fs` apply path (`VaultPath::parse` + `VaultRoot::resolve` + deny-list +
//! `atomic_write` + `WriteLog::record` — D-01), so sync never grows a second atomic-write path and the
//! watcher drops the echo. The primary keeps its own bytes; the conflict copy holds the other side's
//! bytes; both survive byte-exact — never a silent overwrite (SYNC-02, the lossless invariant).
//!
//! The `neg_sync_last_writer_wins` negative control (03-05 feature, OFF by default, NEVER in a
//! `default` set — 03-18 audit S7) replaces the conflict copy with a last-writer-wins overwrite of the
//! primary and is proven by 03-18 to FAIL `tests/conflict.rs::conflict_never_overwrites`.
//!
//! NOTE on the timestamp: the shared `vault-fs::VaultPath::parse` rejects any path component
//! containing `:` (a Windows drive-form guard), so the conflict copy uses a **colon-free**
//! `YYYY-MM-DDTHHMMSSZ` basic-format timestamp (03-RESEARCH's Obsidian-style `.sync-conflict-<ts>`
//! alternative) rather than a colon-bearing extended ISO-8601 — otherwise the lossless write would be
//! rejected before a byte reached disk.

use crate::error::SyncError;
use crate::naming::conflict_copy_name;
use vault_fs::{VaultRoot, WriteLog};

/// Build the lossless conflict-copy path for the primary `rel`, inserting
/// ` (conflict <device_short> <ts>)` before the file name's extension (D-14). Thin, single-home
/// wrapper over [`crate::naming::conflict_copy_name`] so the engine never re-derives the naming rule.
pub fn conflict_name(rel: &str, device_short: &str, ts: &str) -> String {
    conflict_copy_name(rel, device_short, ts)
}

/// Write `remote_bytes` to the byte-exact sibling conflict copy of `rel`, leaving the primary `rel`
/// **untouched** (SYNC-02, D-14). The copy is written through the hardened, path-validated atomic
/// apply (`crate::apply::apply_remote`: `VaultPath::parse` -> `VaultRoot::resolve` -> deny-list ->
/// `atomic_write` -> `WriteLog::record`), reusing the single sync-core writer — no second write path.
/// Returns the conflict-copy's vault-relative path (so the caller can register it in the manifest).
#[cfg(not(feature = "neg_sync_last_writer_wins"))]
pub fn write_conflict_copy(
    root: &VaultRoot,
    write_log: &WriteLog,
    rel: &str,
    remote_bytes: &[u8],
    device_short: &str,
    ts: &str,
) -> Result<String, SyncError> {
    let conflict_rel = conflict_name(rel, device_short, ts);
    // The primary `rel` is NEVER passed to a writer here — only the conflict copy is written.
    crate::apply::apply_remote(root, write_log, &conflict_rel, remote_bytes)?;
    Ok(conflict_rel)
}

/// NEGATIVE CONTROL (`neg_sync_last_writer_wins`, 03-05/03-18) — the lossless-invariant violation.
///
/// Instead of a sibling conflict copy, this resolves the concurrency **last-writer-wins**: it
/// overwrites the PRIMARY `rel` with the remote bytes and writes NO conflict copy, silently losing the
/// local edit. 03-18's `run-negative-controls.sh` builds `--features neg_sync_last_writer_wins` and
/// proves this makes `tests/conflict.rs::conflict_never_overwrites` FAIL — the mutation is never in any
/// `default` feature set. Do NOT "fix" this arm; its wrongness is the point.
#[cfg(feature = "neg_sync_last_writer_wins")]
pub fn write_conflict_copy(
    root: &VaultRoot,
    write_log: &WriteLog,
    rel: &str,
    remote_bytes: &[u8],
    _device_short: &str,
    _ts: &str,
) -> Result<String, SyncError> {
    // LWW: clobber the primary, drop the local edit. Returns the PRIMARY path (no conflict copy) so
    // the caller can see the primary itself was the write target.
    crate::apply::apply_remote(root, write_log, rel, remote_bytes)?;
    Ok(rel.to_string())
}

/// A colon-free, filesystem-safe UTC timestamp (`YYYY-MM-DDTHHMMSSZ`) for a conflict-copy name.
///
/// Pure integer civil-from-days (Howard Hinnant's algorithm) over `SystemTime` — no date-library
/// dependency (D-04 package gate: no new deps) and no colons (`vault-fs::VaultPath` forbids them).
pub fn now_timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (hh, mm, ss) = (rem / 3600, (rem % 3600) / 60, rem % 60);

    // civil_from_days: days since 1970-01-01 -> (year, month, day). Pure integer, exact.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = if m <= 2 { y + 1 } else { y };

    format!("{year:04}-{m:02}-{d:02}T{hh:02}{mm:02}{ss:02}Z")
}

#[cfg(all(test, not(feature = "neg_sync_last_writer_wins")))]
mod tests {
    use super::*;
    use crate::naming::CONFLICT_INFIX;
    use vault_fs::{hex_sha256, VaultRoot};

    fn vault() -> (tempfile::TempDir, VaultRoot) {
        let dir = tempfile::tempdir().unwrap();
        let root = VaultRoot::new(dir.path()).unwrap();
        (dir, root)
    }

    #[test]
    fn writes_the_remote_bytes_to_a_sibling_and_never_touches_the_primary() {
        let (_dir, root) = vault();
        let log = WriteLog::new();
        let primary = b"# Shared\n\nmy own local edit\n";
        let remote = b"# Shared\n\nthe other machine's edit\n";

        // Seed the primary (as a prior local save).
        std::fs::write(root.path().join("Shared Note.md"), primary).unwrap();

        let conflict_rel =
            write_conflict_copy(&root, &log, "Shared Note.md", remote, "dev12345", "2026-10-26T120000Z")
                .unwrap();

        // The copy carries the shared infix and lands beside the primary with the REMOTE bytes.
        assert!(conflict_rel.contains(CONFLICT_INFIX.trim()), "copy name carries the shared infix");
        assert_eq!(std::fs::read(root.path().join(&conflict_rel)).unwrap(), remote);
        // The primary is byte-identical — never overwritten (SYNC-02, D-14).
        assert_eq!(std::fs::read(root.path().join("Shared Note.md")).unwrap(), primary);
        // The write was recorded so the watcher drops the echo (D-01).
        assert!(log.matches(&conflict_rel, &hex_sha256(remote)));
    }

    #[test]
    fn timestamp_is_colon_free_and_parseable_as_a_vault_path() {
        let ts = now_timestamp();
        assert!(!ts.contains(':'), "ts must be colon-free (vault-fs forbids ':') — got {ts}");
        // The full conflict name must be a valid VaultPath (colon-free, no `..`, relative).
        let name = conflict_name("Note.md", "dev12345", &ts);
        assert!(vault_fs::VaultPath::parse(&name).is_ok(), "conflict name must be a valid vault path");
    }
}
