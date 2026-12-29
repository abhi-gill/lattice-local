//! SYNC-02 — conflict determinism + byte-stability spec, RED-first (plan 03-05, D-14/D-17).
//!
//! The lossless invariant: when per-device version vectors detect a *concurrent* edit to the same
//! note, the local file is NEVER silently overwritten. The remote bytes are preserved in a sibling
//! `Note (conflict <device> <ISO8601>).md` copy (03-RESEARCH Pattern 3) written atomically via
//! `vault-fs`, and BOTH versions survive on BOTH machines. This is the spec the
//! `neg_sync_last_writer_wins` negative control must FAIL (03-18).
//!
//! RED now: `run_to_quiescence` is `unimplemented!()` until the conflict engine lands (03-13, on the
//! 03-08 engine). The suite compiles against the real harness + the shared `sync_core::CONFLICT_INFIX`
//! naming contract and fails on unimplemented BEHAVIOR.

mod support;

use support::two_machine::TwoMachine;
use sync_core::CONFLICT_INFIX;

const BASE: &[u8] = b"# Shared Note\n\noriginal line\n";
const LOCAL_EDIT: &[u8] = b"# Shared Note\n\noriginal line\nedited on machine 0\n";
const REMOTE_EDIT: &[u8] = b"# Shared Note\n\noriginal line\nedited on machine 1\n";

/// Count conflict copies on a machine by the shared naming contract (`CONFLICT_INFIX`).
fn conflict_copies(m: &support::temp_vault::TempVault) -> Vec<String> {
    m.tree_hashes()
        .into_keys()
        .filter(|p| p.contains(CONFLICT_INFIX.trim()))
        .collect()
}

/// The lossless-convergence oracle for a *symmetric* concurrent edit (D-14, SYNC-02).
///
/// A symmetric concurrent edit canNOT produce byte-identical trees across machines (the standard
/// `assert_tree_equal` convergence oracle): each machine keeps its OWN edit as the primary
/// `Shared Note.md` — the file is never opened for write, the lossless invariant — so the two
/// primaries differ by construction. The guarantee that DOES hold, and the one SYNC-02 actually
/// promises, is that **no edit is ever lost**: on BOTH machines the complete set of surviving bytes
/// (primary + conflict copies) is exactly `{own edit, other's edit}`, byte-exact. This asserts that
/// stronger lossless property directly rather than the impossible tree-identity one.
fn assert_both_edits_survive(tm: &TwoMachine, local_edit: &[u8], remote_edit: &[u8]) {
    let mut want = vec![local_edit.to_vec(), remote_edit.to_vec()];
    want.sort();
    for i in 0..2 {
        let m = tm.machine(i);
        let mut got = vec![m.read_note("Shared Note.md")];
        for c in conflict_copies(m) {
            got.push(m.read_note(&c));
        }
        got.sort();
        assert_eq!(
            got, want,
            "03-13: machine {i} must preserve BOTH edits byte-exact (lossless convergence, D-14) — \
             no edit may be lost to a silent overwrite (SYNC-02)",
        );
    }
}

/// SYNC-02 (03-13): both machines edit the SAME note concurrently → the primary note is never
/// overwritten and the remote edit is preserved byte-exact in a conflict copy, on both machines.
#[tokio::test]
async fn conflict_never_overwrites() {
    let mut tm = TwoMachine::custom("http://127.0.0.1:0");

    // Both start from the same base note and sync it (quiescent, identical).
    tm.machine(0).write_note("Shared Note.md", BASE);
    tm.machine(1).write_note("Shared Note.md", BASE);
    tm.run_to_quiescence().await; // RED until 03-08/03-13

    // Concurrent edits: each machine bumps its own device version vector independently.
    tm.machine(0).write_note("Shared Note.md", LOCAL_EDIT);
    tm.machine(1).write_note("Shared Note.md", REMOTE_EDIT);
    tm.run_to_quiescence().await; // RED until 03-08/03-13

    for i in 0..2 {
        let m = tm.machine(i);
        // The primary note keeps THIS machine's own local bytes — NEVER silently overwritten (D-14).
        let own = if i == 0 { LOCAL_EDIT } else { REMOTE_EDIT };
        let other = if i == 0 { REMOTE_EDIT } else { LOCAL_EDIT };
        assert_eq!(
            m.read_note("Shared Note.md"),
            own,
            "03-13: machine {i} primary note must retain its own local bytes (never overwritten)",
        );

        // Exactly one conflict copy exists, holding the OTHER machine's bytes byte-exact.
        let copies = conflict_copies(m);
        assert_eq!(
            copies.len(),
            1,
            "03-13: machine {i} must have exactly one conflict copy, found {copies:?}",
        );
        assert_eq!(
            m.read_note(&copies[0]),
            other,
            "03-13: the conflict copy on machine {i} must preserve the remote bytes byte-exact",
        );
    }

    // Lossless convergence (D-14, SYNC-02): both edits survive byte-exact on BOTH machines. A
    // symmetric concurrent edit keeps each machine's own primary un-overwritten, so byte-identical
    // trees are impossible by construction; the real invariant is that no edit is ever lost.
    assert_both_edits_survive(&tm, LOCAL_EDIT, REMOTE_EDIT);
}

/// Pitfall 3 (03-13): a conflict copy must not itself re-conflict. A second quiescence round after
/// the conflict was created produces NO further conflict files (unique terminal name + fresh VV).
#[tokio::test]
async fn conflict_copy_does_not_reconflict() {
    let mut tm = TwoMachine::custom("http://127.0.0.1:0");

    tm.machine(0).write_note("Shared Note.md", BASE);
    tm.machine(1).write_note("Shared Note.md", BASE);
    tm.run_to_quiescence().await; // RED until 03-08/03-13

    tm.machine(0).write_note("Shared Note.md", LOCAL_EDIT);
    tm.machine(1).write_note("Shared Note.md", REMOTE_EDIT);
    tm.run_to_quiescence().await; // first round creates the conflict copy

    let before = conflict_copies(tm.machine(0)).len();
    assert_eq!(before, 1, "03-13: first round must create exactly one conflict copy");

    // A second round with no new user edits must NOT fan out more conflict copies.
    tm.run_to_quiescence().await;
    let after = conflict_copies(tm.machine(0)).len();
    assert_eq!(
        after, before,
        "03-13: a conflict copy must not re-conflict (Pitfall 3) — count went {before} -> {after}",
    );
    // Still lossless after the second (no-op) round: both edits survive byte-exact on both machines.
    assert_both_edits_survive(&tm, LOCAL_EDIT, REMOTE_EDIT);
}
