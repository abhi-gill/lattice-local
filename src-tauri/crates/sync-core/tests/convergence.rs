//! SYNC-01 / SYNC-05 — two-machine convergence spec, RED-first (plan 03-05, D-17).
//!
//! These suites are the load-bearing convergence gate. They are authored BEFORE the engine so the
//! guarantee is specified, not retrofitted: two independent vaults driven through one shared
//! transport MUST reach byte-identical on-disk state (D-14 lossless invariant), over BOTH the custom
//! backend (SYNC-01) and a bare git remote (SYNC-05, D-11), and the drive loop MUST terminate — never
//! self-trigger into a push/echo loop (03-RESEARCH Pattern 4).
//!
//! They currently fail RED: `TwoMachine::run_to_quiescence()` is `unimplemented!()` until the engine
//! and providers land (03-08 engine, 03-11 custom convergence, 03-14 git convergence). The failure
//! message names those plans — proving the spec bites on unimplemented BEHAVIOR, not a compile gap.
//! `assert_tree_equal()` / `TempVault` are already real, so the moment the engine lands these run green.

mod support;

use support::two_machine::TwoMachine;

/// A realistic note body with a wikilink + frontmatter, so convergence is asserted on real content.
const WELCOME: &[u8] = b"---\ntitle: Welcome\n---\n# Welcome\n\nSee [[Daily/2026-10-26]] for today.\n";
const DAILY: &[u8] = b"# 2026-10-26\n\n- [ ] ship phase 3\n";

/// 03-11: a single edit on machine 0 propagates to machine 1, byte-identical, via the custom backend.
///
/// NOTE: `http://127.0.0.1:0` is a placeholder base_url — the harness never dials it today because
/// `run_to_quiescence` is unimplemented. 03-11 binds a real `InprocServer` here and runs the loop.
#[tokio::test]
async fn convergence_two_machines() {
    let mut tm = TwoMachine::custom("http://127.0.0.1:0");

    tm.machine(0).write_note("Welcome.md", WELCOME);

    // RED until 03-08/03-11: drive change-detect + push + pull to quiescence.
    tm.run_to_quiescence().await;

    // Both vaults converged to identical bytes (D-14).
    tm.assert_tree_equal();
    assert_eq!(
        tm.machine(1).read_note("Welcome.md"),
        WELCOME,
        "03-11: machine 1 must receive machine 0's note byte-identical",
    );
}

/// 03-11: edits made independently on EACH side both converge (no edit is lost on either machine).
#[tokio::test]
async fn convergence_merges_independent_edits() {
    let mut tm = TwoMachine::custom("http://127.0.0.1:0");

    tm.machine(0).write_note("Welcome.md", WELCOME);
    tm.machine(1).write_note("Daily/2026-10-26.md", DAILY);

    tm.run_to_quiescence().await; // RED until 03-08/03-11

    tm.assert_tree_equal();
    assert_eq!(tm.machine(1).read_note("Welcome.md"), WELCOME, "03-11: m0's note reaches m1");
    assert_eq!(
        tm.machine(0).read_note("Daily/2026-10-26.md"),
        DAILY,
        "03-11: m1's note reaches m0",
    );
}

/// SYNC-05 (03-14): the git provider converges two machines over a shared bare repo (plaintext paths
/// in the remote by design, D-11).
#[tokio::test]
async fn git_provider_converges() {
    let dir = tempfile::tempdir().expect("temp dir for bare repo");
    let bare = dir.path().join("remote.git");
    let mut tm = TwoMachine::git(&bare);

    tm.machine(0).write_note("Welcome.md", WELCOME);

    tm.run_to_quiescence().await; // RED until 03-08/03-14

    tm.assert_tree_equal();
    assert_eq!(
        tm.machine(1).read_note("Welcome.md"),
        WELCOME,
        "03-14: git provider must converge both vaults byte-identical (SYNC-05)",
    );
}

/// 03-RESEARCH Pattern 4 (03-11): a sync-applied write must NOT re-trigger as a fresh local edit.
/// `run_to_quiescence` is bounded by `MAX_ROUNDS`; this test asserts it terminates (returns) and
/// leaves the two vaults converged after a single edit — i.e. no self-trigger push/echo loop.
#[tokio::test]
async fn no_self_trigger_loop() {
    let mut tm = TwoMachine::custom("http://127.0.0.1:0");

    tm.machine(0).write_note("Welcome.md", WELCOME);

    // RED until 03-08/03-11. When green, this call RETURNS (does not hang) because the engine marks
    // the applied hash as the synced base + consults the WriteLog to drop the watcher echo.
    tm.run_to_quiescence().await;

    tm.assert_tree_equal();
    // A second quiescence round with no new user edit must be a no-op that also terminates.
    tm.run_to_quiescence().await;
    tm.assert_tree_equal();
}
