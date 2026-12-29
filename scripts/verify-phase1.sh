#!/usr/bin/env bash
# Phase 1 exit gate (plan 01-27). One command, sequential, non-zero on any failure.
# usage: verify-phase1.sh [--realvault-only]
# Prepares the pinned tracked-files-only clone of the real vault (prepare-fixture-vault.sh; the source
# vault is never written and its .env is never read), exports LATTICE_FIXTURE_VAULT, runs every step,
# prints a PASS/FAIL table, removes the temp clone on exit. Step output is captured to a log and shown
# only on failure; logs are scanned counts-only (note names/content are never printed by the tests).
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

REALVAULT_ONLY=0
[ "${1:-}" = "--realvault-only" ] && REALVAULT_ONLY=1

TMP="$(mktemp -d "${TMPDIR:-/tmp}/lattice-p1-gate.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT
CLONE="$TMP/vault"
bash scripts/prepare-fixture-vault.sh "$CLONE" >/dev/null || { echo "FAIL: could not prepare pinned fixture clone" >&2; exit 1; }
export LATTICE_FIXTURE_VAULT="$CLONE"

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
  # Counts-only summary lines (perf numbers, real-vault counts); never note names/content.
  grep -hE "^(real vault|synthetic|perf):|scan_ms|search_ms|^test result" "$log" 2>/dev/null | head -n 12 | sed 's/^/   /' || true
}

in_tauri() { ( cd "$ROOT/src-tauri" && "$@" ); }
real_index_and_search() {
  in_tauri cargo test -p vault-index --test real_vault -- --nocapture &&
    in_tauri cargo test -p vault-search --test search -- --nocapture within_budget
}
realvault_vitest() { pnpm vitest run src/editor/realvault --reporter=verbose; }

if [ "$REALVAULT_ONLY" = 1 ]; then
  step "editor real-vault byte stability" realvault_vitest
else
  step "cargo test --workspace" in_tauri cargo test --workspace
  step "vault-fs byte_stability (real vault)" in_tauri cargo test -p vault-fs --test byte_stability -- --nocapture
  step "vault-index real_vault + search budgets" real_index_and_search
  step "pnpm test (unit + lint + boundary)" pnpm test
  step "audit:bundle" pnpm run audit:bundle
  step "test:fidelity" pnpm test:fidelity
  step "playwright (all e2e incl. perf budgets)" pnpm exec playwright test --reporter=list
  step "editor real-vault byte stability" realvault_vitest
fi

echo
echo "== Phase 1 gate =="
for i in "${!NAMES[@]}"; do printf '  %-4s %s\n' "${RESULTS[$i]}" "${NAMES[$i]}"; done
if [ "$FAILED" = 0 ]; then echo "PHASE 1 GATE: PASS"; else echo "PHASE 1 GATE: FAIL"; fi
exit "$FAILED"
