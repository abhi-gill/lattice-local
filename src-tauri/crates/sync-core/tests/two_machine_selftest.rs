//! Self-test for the two-machine convergence harness (plan 03-03).
//!
//! Required so cargo compiles `tests/support/*` (a bare support subdir is never built on its own).
//! It pins the implemented surface — `TempVault` byte-exact hashing, both provider modes'
//! construction, and the real `assert_tree_equal` — without touching `run_to_quiescence`, which
//! stays `unimplemented!()` until the engine lands in 03-08.

mod support;

use support::temp_vault::TempVault;
use support::two_machine::TwoMachine;

#[test]
fn temp_vault_tree_hashes_are_byte_exact() {
    let v = TempVault::new();
    v.write_note("Notes/a.md", b"hello");
    v.write_note("b.md", b"world");

    let hashes = v.tree_hashes();
    assert_eq!(hashes.len(), 2);
    assert_eq!(hashes["Notes/a.md"], blake3::hash(b"hello").to_hex().to_string());
    assert_eq!(hashes["b.md"], blake3::hash(b"world").to_hex().to_string());
    assert_eq!(v.read_note("Notes/a.md"), b"hello");

    // Distinct per-vault device ids (version-vector keys).
    assert_ne!(v.device().as_str(), TempVault::new().device().as_str());
}

#[test]
fn custom_mode_tree_equality_is_real() {
    let tm = TwoMachine::custom("http://127.0.0.1:0");
    tm.machine(0).write_note("x.md", b"same bytes");
    tm.machine(1).write_note("x.md", b"same bytes");
    tm.assert_tree_equal(); // identical content => passes without any engine

    tm.machine(1).write_note("x.md", b"different");
    let divergent = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tm.assert_tree_equal()));
    assert!(divergent.is_err(), "assert_tree_equal must catch divergent bytes");
}

#[test]
fn git_mode_initializes_a_bare_repo() {
    let dir = tempfile::tempdir().unwrap();
    let bare = dir.path().join("remote.git");
    let _tm = TwoMachine::git(&bare);
    assert!(bare.join("HEAD").exists(), "bare repo should be initialized (SYNC-05)");
}
