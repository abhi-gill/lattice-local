//! Conflict-copy naming contract (D-14, 03-RESEARCH Pattern 3).
//!
//! When per-device version vectors detect a concurrent edit (SYNC-02), the local file is NEVER
//! overwritten; the *remote* bytes are written to a sibling copy named
//! `Note (conflict <device-short> <ISO8601>).md`. This module is the single home of that naming
//! rule so the conflict engine (lands 03-13) and the RED determinism suite (`tests/conflict.rs`,
//! 03-05) agree on the exact shape — a shared const the engine reuses rather than re-deriving.

/// The literal infix a conflict copy's file name carries, e.g. `Note (conflict dev1234 …).md`.
/// Trimmed of the leading space, this is also the substring `tree_hashes()` filters on to list
/// conflict copies. Keeping it here means the engine and the tests never hardcode it twice (D-14).
pub const CONFLICT_INFIX: &str = " (conflict ";

/// Max characters of a `DeviceId` kept in a conflict file name — enough to disambiguate concurrent
/// devices without bloating the name (03-RESEARCH Pattern 3 "<device-short>").
pub const DEVICE_SHORT_LEN: usize = 8;

/// Shorten a device id for use inside a conflict file name (first [`DEVICE_SHORT_LEN`] chars).
pub fn device_short(device_id: &str) -> String {
    device_id.chars().take(DEVICE_SHORT_LEN).collect()
}

/// Build the lossless conflict-copy path for `rel` (a vault-relative, forward-slash path), inserting
/// ` (conflict <device_short> <ts_iso8601>)` before the final extension of the *file name* only
/// (D-14). Directory segments are preserved untouched so the copy lands beside its original.
///
/// Examples:
/// - `conflict_copy_name("Notes/Daily.md", "dev12345", "2026-10-26T12:00:00Z")`
///   → `Notes/Daily (conflict dev12345 2026-10-26T12:00:00Z).md`
/// - `conflict_copy_name("README", "dev12345", "…")` (no extension)
///   → `README (conflict dev12345 …)`
pub fn conflict_copy_name(rel: &str, device_short: &str, ts_iso8601: &str) -> String {
    let (dir, name) = match rel.rsplit_once('/') {
        Some((d, n)) => (Some(d), n),
        None => (None, rel),
    };
    // Only split on an extension dot that belongs to the file name (never a dot in a dir segment).
    let marked = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => {
            format!("{stem} (conflict {device_short} {ts_iso8601}).{ext}")
        }
        _ => format!("{name} (conflict {device_short} {ts_iso8601})"),
    };
    match dir {
        Some(d) => format!("{d}/{marked}"),
        None => marked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserts_marker_before_extension() {
        let n = conflict_copy_name("Notes/Daily.md", "dev12345", "2026-10-26T12:00:00Z");
        assert_eq!(n, "Notes/Daily (conflict dev12345 2026-10-26T12:00:00Z).md");
        // The name carries the shared infix the engine + tests filter on.
        assert!(n.contains(CONFLICT_INFIX.trim()));
    }

    #[test]
    fn handles_no_extension_and_root_files() {
        assert_eq!(conflict_copy_name("README", "d", "T"), "README (conflict d T)");
        assert_eq!(conflict_copy_name("a.md", "d", "T"), "a (conflict d T).md");
    }

    #[test]
    fn does_not_split_on_a_dot_in_a_directory_segment() {
        // The dot is in the dir, not the file name → treated as "no extension".
        assert_eq!(conflict_copy_name("v1.2/note", "d", "T"), "v1.2/note (conflict d T)");
    }

    #[test]
    fn device_short_truncates() {
        assert_eq!(device_short("0123456789abcdef"), "01234567");
        assert_eq!(device_short("abc"), "abc");
    }
}
