#!/usr/bin/env bash
# Phase 6 exit gate (plan 06-10). One command, sequential, non-zero on any failure.
# Usage: verify-phase6.sh [--with-rust] [--owner-vault]
# Step output is captured to a log and shown only on failure; summary lines are counts-only.
# The owner vault is never touched unless --owner-vault is passed with LATTICE_OWNER_VAULT set.
set -uo pipefail

WITH_RUST=0
OWNER=0
for a in "$@"; do
  case "$a" in
    --with-rust) WITH_RUST=1 ;;
    --owner-vault) OWNER=1 ;;
    *) echo "unknown argument: $a" >&2; exit 2 ;;
  esac
done

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
export CARGO_INCREMENTAL=0
[ "$OWNER" = 1 ] || unset LATTICE_OWNER_VAULT

TMP="$(mktemp -d "${TMPDIR:-/tmp}/lattice-p6-gate.XXXXXX")"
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
  grep -hE "^test result|^Test Files|^ +Tests |^[0-9]+ passed|svelte-check found|COMPLETED|^AUDIT|^PASS|^FAIL" "$log" 2>/dev/null | head -n 12 | sed 's/^/   /' || true
}

skip() {
  echo ">> $1"
  echo "   skipped: $2"
  NAMES+=("$1")
  RESULTS+=("SKIP")
}

step "golden corpus reproducible (--check)" node scripts/make-okf-golden.mjs --check
step "OKF parity: golden, datetime, scope, textutils, differential" pnpm exec vitest run src/agent/okf
step "dashboards unit (src/agent)" pnpm exec vitest run src/agent
step "read-only + commands.list pin audit" pnpm exec vitest run tests/audit/agent-readonly.test.ts
step "boundary audit" pnpm run audit:boundary
step "brain isolation audit" pnpm run audit:brain
step "pnpm check (svelte-check)" pnpm check
step "pnpm lint" pnpm lint
if [ "$WITH_RUST" = 1 ]; then
  step "cargo test --workspace (incl. acl_drift)" bash -c 'cd src-tauri && cargo test --workspace'
else
  skip "cargo test --workspace" "no Rust changed in Phase 6; pass --with-rust to run"
fi
step "playwright agent dashboards e2e" pnpm exec playwright test e2e/agent-dashboards.spec.ts --reporter=list --retries=1

echo
echo "== Phase 6 gate =="
for i in "${!NAMES[@]}"; do printf '  %-4s %s\n' "${RESULTS[$i]}" "${NAMES[$i]}"; done
if [ "$FAILED" = 0 ]; then echo "PHASE 6 GATE: PASS"; else echo "PHASE 6 GATE: FAIL"; fi
exit "$FAILED"
