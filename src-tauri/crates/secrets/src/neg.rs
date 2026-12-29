//! NEGATIVE CONTROL (03-05 D-17, AUTH-04, D-13) — compiled ONLY under the off-by-default
//! `neg_token_to_disk` feature; NEVER in a `default` feature set.
//!
//! When the feature is enabled, `chunked::set` calls [`leak_to_disk`], writing the token to a file
//! instead of keeping it only in the keychain. This DELIBERATELY violates the keychain-only invariant
//! (D-13) so 03-18's `run-negative-controls.sh` keychain-only / token-to-disk audit FAILS when the
//! feature is on — proving the audit actually bites. The file I/O lives here (not in `chunked.rs`) so
//! the keychain-only grep gate on `chunked.rs` stays at zero.

use std::io::Write as _;

/// Leak `value` to a temp file (negative control only). Best-effort; errors are ignored because this
/// exists solely to be detected by the audit, not to be robust.
pub(crate) fn leak_to_disk(value: &str) {
    let path = std::env::temp_dir().join("lattice-neg-token-to-disk.txt");
    if let Ok(mut f) = std::fs::File::create(path) {
        let _ = f.write_all(value.as_bytes());
    }
}
