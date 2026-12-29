#!/usr/bin/env bash
# Phase 3 exit gate (SYNC-01..05, AUTH-01..04; plan 03-18, D-17). One command, sequential, non-zero on
# any failure. Modeled on verify-phase4.sh: a step() helper, a PASS/FAIL table, trap cleanup, and
# counts-only log scanning (note names / content / crypto canaries are NEVER printed — T-03-18-1).
# Exits 0 only when the whole subsystem is green: workspace tests, the load-bearing convergence /
# conflict / crypto / recovery / account / OIDC / chunking suites, the lattice sync/auth surface +
# ACL + no-secret-getter, clippy, the TS unit/lint/boundary/sync/e2e audits, svelte-check, the
# sync/auth Playwright spec, the four Phase-3 negative controls (each proven to FAIL its mapped test),
# the reqwest-0.13-single-version dependency-hygiene check (D-02), and the 21-command surface grep.
# usage: scripts/verify-phase3.sh
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
export CARGO_INCREMENTAL=0

TMP="$(mktemp -d "${TMPDIR:-/tmp}/lattice-p3-gate.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT

NAMES=()
RESULTS=()
FAILED=0

step() {
  local name="$1"; shift
  local log="$TMP/step-$((${#NAMES[@]}+1)).log"
  echo ">> $name"
  if "$@" >"$log" 2>&1; then
    RESULTS+=("PASS")
  else
    RESULTS+=("FAIL")
    FAILED=1
    echo "-- last lines of failing step ($name) --" >&2
    tail -n 40 "$log" >&2
  fi
  NAMES+=("$name")
  # Counts-only summary lines (test result tallies, audit verdicts); never note names/content/canaries.
  grep -hE "^(test result|Test Files|[0-9]+ passed)|svelte-check found|^audit-|^PASS|^FAIL|dependency hygiene|sync/auth commands|negative-control results" "$log" 2>/dev/null | head -n 14 | sed 's/^/   /' || true
}

in_tauri() { ( cd "$ROOT/src-tauri" && "$@" ); }

# (2) The load-bearing suites, named individually so a regression points at the exact invariant.
loadbearing_suites() {
  in_tauri cargo test -p sync-core --test convergence --test conflict --test e2e_integration || return 1
  in_tauri cargo test -p sync-crypto --test e2e || return 1          # crypto round-trip + recovery + no-plaintext-fallback
  in_tauri cargo test -p sync-server --test account || return 1      # built-in account (argon2id), AUTH-01
  in_tauri cargo test -p auth --test oidc || return 1                # OIDC discovery + PKCE vs the mock issuer
  in_tauri cargo test -p secrets --test chunk || return 1            # keychain chunking under the Windows cap, AUTH-04
  echo "load-bearing sync/auth/crypto suites green"
}

# (5) The TypeScript gate: unit + lint + capability/brain boundary, plus the Phase-3 sync-boundary +
# e2e-ciphertext audits and their self-tests (prove the audit logic itself). `pnpm test` is expanded
# into its constituent steps so test:unit can be retried in isolation.
#
# vitest teardown flake (NOT a Phase-3 issue): under full-suite load vitest's worker pool
# intermittently throws `EnvironmentTeardownError: Closing rpc while "onUserConsoleLog" was pending`
# originating from the Phase-5 fixture `src/plugin-host/fixtures/real-git.test.ts`, exiting non-zero
# even though ALL 1820 tests pass (0 test failures). Run in isolation that file is 100% stable, so it
# is a worker-pool teardown RPC race, not a real failure. We retry test:unit up to 3x — exactly the
# flake-tolerance the gate already applies to Playwright (`--retries=1`) and the cold-vite warm step.
# A DETERMINISTIC test failure fails every attempt, so this never masks a real regression.
run_test_unit() {
  local attempt
  for attempt in 1 2 3; do
    if pnpm test:unit; then return 0; fi
    echo ">> test:unit attempt $attempt failed — retrying (known vitest worker teardown flake, real-git.test.ts; all tests pass, 0 failures expected)"
  done
  return 1
}
frontend_gate() {
  run_test_unit || return 1
  pnpm lint || return 1
  pnpm run audit:boundary || return 1
  pnpm run audit:brain || return 1
  pnpm run audit:sync:selftest || return 1
  pnpm run audit:e2e:selftest || return 1
  pnpm run audit:sync || return 1
  pnpm run audit:e2e || return 1
  echo "frontend gate + sync/e2e audits green"
}

# (9) reqwest must be a single 0.13.x in the whole tree (D-02; CLAUDE.md "0.12" is stale).
dependency_hygiene() {
  local all dup
  all="$(in_tauri cargo tree -p lattice 2>&1 | grep -oE 'reqwest v[0-9]+\.[0-9]+\.[0-9]+' | sort -u)"
  [ "$(echo "$all" | grep -c .)" = 1 ] || { echo "expected one reqwest version, got: $all"; return 1; }
  echo "$all" | grep -qE 'reqwest v0\.13\.' || { echo "reqwest is not 0.13.x: $all"; return 1; }
  dup="$(in_tauri cargo tree -d -p lattice 2>&1 | grep -E '^reqwest v' || true)"
  [ -z "$dup" ] || { echo "duplicate reqwest present: $dup"; return 1; }
  echo "dependency hygiene ok ($all, no duplicates)"
}

# (10) The registered surface: exactly 21 sync_/auth_ commands, none secret-shaped (D-13).
surface_hygiene() {
  local n bad
  n="$(grep -cE '^(sync|auth)_' src-tauri/commands.list)"
  [ "$n" = 21 ] || { echo "expected 21 sync_/auth_ commands, found $n"; return 1; }
  bad="$(grep -E '^(sync|auth)_' src-tauri/commands.list | grep -ciE 'token|secret|password|passphrase' || true)"
  [ "$bad" = 0 ] || { echo "$bad secret-shaped sync_/auth_ command name(s)"; return 1; }
  echo "sync/auth commands: $n, secret-shaped: 0"
}

# The first Playwright run against a cold vite dev server races dependency re-optimisation and can
# fail a spec on timing alone. Warm the server once (result ignored; the real step below gates).
warm_vite() { pnpm exec playwright test e2e/sync-auth.spec.ts --reporter=line >/dev/null 2>&1 || true; return 0; }

# ── The gate, in order ────────────────────────────────────────────────────────────────────────────
step "cargo test --workspace"                                   in_tauri cargo test --workspace
step "load-bearing convergence/conflict/e2e/crypto/account/oidc/chunk suites" loadbearing_suites
step "lattice sync/auth surface + acl_drift + no_secret_getter + sync_commands" in_tauri cargo test -p lattice --test sync_surface --test acl_drift --test no_secret_getter --test sync_commands
step "cargo clippy -D warnings"                                 in_tauri cargo clippy --workspace --all-targets -- -D warnings
step "pnpm test + audit:sync + audit:e2e (+ self-tests)"        frontend_gate
step "pnpm check (svelte-check)"                                pnpm check
step "warm dev server (non-gating)"                             warm_vite
step "playwright sync/auth spec"                                pnpm exec playwright test e2e/sync-auth.spec.ts --reporter=list --retries=1
step "negative controls (4 Phase-3 + Phase-4/5 regression)"     bash scripts/run-negative-controls.sh
step "dependency hygiene (single reqwest 0.13)"                 dependency_hygiene
step "command surface (21 sync_/auth_, none secret-shaped)"     surface_hygiene

echo
echo "== Phase 3 gate =="
for i in "${!NAMES[@]}"; do printf '  %-4s %s\n' "${RESULTS[$i]}" "${NAMES[$i]}"; done
if [ "$FAILED" = 0 ]; then echo "PHASE 3 GATE: PASS"; else echo "PHASE 3 GATE: FAIL"; fi
exit "$FAILED"
