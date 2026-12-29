#!/usr/bin/env bash
# Negative controls (plan 04-26, BRAIN-11): the isolation suite must FAIL for each deliberately
# broken build. Each mutation is a cargo feature (off by default, never in a bundle/release).
# PASS in the table means "the mutation was caught".
set -uo pipefail
# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env"
export CARGO_INCREMENTAL=0
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT/src-tauri" || exit 2
LOG="$(mktemp -d)"
trap 'rm -rf "$LOG"' EXIT

# feature:mapped test(s) (the first is the cargo filter; every name must appear in the output as FAILED)
MUTATIONS=(
  "neg_shared_header:t_iso_01"
  "neg_shared_cache:t_iso_08"
  "neg_keep_credential:t_iso_02"
  "neg_follow_redirect:t_iso_03"
  "neg_log_secret:t_iso_05"
  "neg_write_fanout:t_iso_07"
  "neg_stdio_inherit_env:t_iso_12"
)

# Every feature variant leaves a full lattice lib + test binary behind; on a small disk that adds
# up. Drop the stale variant artifacts before each build (a rebuild of lattice is cheap).
prune() {
  rm -rf target/debug/incremental
  rm -f target/debug/deps/brain_isolation-* target/debug/deps/liblattice_lib-* target/debug/deps/lattice_lib-* \
        target/debug/deps/liblattice-* target/debug/deps/lattice-*
}

declare -a ROWS
rc=0

echo "== baseline: unmutated isolation suite"
prune
if cargo test -p lattice --test brain_isolation >"$LOG/base.log" 2>&1; then
  ROWS+=("PASS  baseline (suite green with all neg_* features off)")
else
  ROWS+=("FAIL  baseline (suite red without any mutation)")
  tail -40 "$LOG/base.log"
  rc=1
fi

for m in "${MUTATIONS[@]}"; do
  feat="${m%%:*}"; test="${m##*:}"
  echo "== mutation $feat (expect $test to fail)"
  prune
  if cargo test -p lattice --features "$feat" --test brain_isolation "$test" >"$LOG/$feat.log" 2>&1; then
    ROWS+=("FAIL  $feat NOT caught: $test passed")
    rc=1
  elif grep -Eq "^test ${test}[A-Za-z0-9_]* \.\.\. FAILED" "$LOG/$feat.log"; then
    ROWS+=("PASS  $feat caught by $test")
  else
    ROWS+=("FAIL  $feat failed but not via $test (build error?)")
    tail -40 "$LOG/$feat.log"
    rc=1
  fi
done

# ── plugin boundary negative controls (plan 05-21, PLGN-06, D-01) ────────────────────────────────
# feature:test-binary:test-name  (the cargo feature is the mutation; the mapped test MUST appear
# FAILED in the output — PASS here means "the deliberate boundary break was caught").
PLUGIN_MUTATIONS=(
  "neg_plugin_trust_client_id:grants:unknown_token_denied"
  "neg_plugin_skip_hash:manifest:wrong_hash_rejected"
  "neg_exec_inherit_env:exec:neg_exec_inherit_env_caught_by_env_scrub"
  "neg_plugin_fs_escape:fs:symlink_to_dotenv_rejected"
  "neg_plugin_http_redirect:http:auth_header_not_forwarded_cross_host"
)

# plugin-host is a small crate; drop its stale variant artifacts between feature builds.
prune_plugin() {
  rm -rf target/debug/incremental
  rm -f target/debug/deps/plugin_host-* target/debug/deps/libplugin_host-*
}

echo "== plugin baseline: unmutated plugin-host suite"
prune_plugin
if cargo test -p plugin-host >"$LOG/plugin-base.log" 2>&1; then
  ROWS+=("PASS  plugin baseline (plugin-host suite green with all neg_* features off)")
else
  ROWS+=("FAIL  plugin baseline (plugin-host suite red without any mutation)")
  tail -40 "$LOG/plugin-base.log"
  rc=1
fi

for m in "${PLUGIN_MUTATIONS[@]}"; do
  IFS=: read -r feat tfile tname <<<"$m"
  echo "== plugin mutation $feat (expect $tfile::$tname to fail)"
  prune_plugin
  if cargo test -p plugin-host --features "$feat" --test "$tfile" "$tname" >"$LOG/$feat.log" 2>&1; then
    ROWS+=("FAIL  $feat NOT caught: $tname passed")
    rc=1
  elif grep -Eq "^test ${tname}[A-Za-z0-9_]* \.\.\. FAILED" "$LOG/$feat.log"; then
    ROWS+=("PASS  $feat caught by $tname")
  else
    ROWS+=("FAIL  $feat failed but not via $tname (build error?)")
    tail -40 "$LOG/$feat.log"
    rc=1
  fi
done

# ── Phase 3 sync/auth/crypto negative controls (plan 03-18, SYNC/AUTH, D-07/D-13/D-14/D-17) ───────
# crate:feature:test-binary:test-name  — build the single crate with the catastrophic-mutation
# feature and assert the mapped test appears FAILED. PASS here means "the deliberate break was
# caught". Each feature is off by default and audit-sync-boundary S7 forbids it in any default set.
PHASE3_MUTATIONS=(
  "sync-core:neg_sync_last_writer_wins:conflict:conflict_never_overwrites"
  "sync-crypto:neg_crypto_plaintext_fallback:e2e:no_plaintext_fallback"
  "sync-core:neg_server_sees_plaintext:e2e_integration:server_sees_only_ciphertext"
  "secrets:neg_token_to_disk:chunk:token_never_touches_disk"
)

# Each neg feature leaves a variant lib + test binary behind; drop the mutated crate's stale
# artifacts before each build so a small disk does not fill (a rebuild of one small crate is cheap).
prune_p3() {
  local crate="$1"
  local under="${crate//-/_}"
  rm -rf target/debug/incremental
  rm -f "target/debug/deps/${under}-"* "target/debug/deps/lib${under}-"* \
        target/debug/deps/conflict-* target/debug/deps/e2e-* target/debug/deps/e2e_integration-* \
        target/debug/deps/chunk-*
}

for m in "${PHASE3_MUTATIONS[@]}"; do
  IFS=: read -r crate feat tfile tname <<<"$m"
  echo "== phase3 mutation $feat (expect $crate $tfile::$tname to fail)"
  prune_p3 "$crate"
  if cargo test -p "$crate" --features "$feat" --test "$tfile" "$tname" >"$LOG/$feat.log" 2>&1; then
    ROWS+=("FAIL  $feat NOT caught: $tname passed")
    rc=1
  elif grep -Eq "^test ${tname}[A-Za-z0-9_]* \.\.\. FAILED" "$LOG/$feat.log"; then
    ROWS+=("PASS  $feat caught by $crate $tname (fails its test as expected)")
  else
    ROWS+=("FAIL  $feat failed but not via $tname (build error?)")
    tail -40 "$LOG/$feat.log"
    rc=1
  fi
done

echo
echo "== negative-control results"
printf '%s\n' "${ROWS[@]}"
exit $rc
