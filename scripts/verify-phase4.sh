#!/usr/bin/env bash
# Phase 4 exit gate (plan 04-27, BRAIN-11). One command, sequential, non-zero on any failure.
# Step output is captured to a log and shown only on failure; the summary lines are counts-only
# (test result lines). Canaries and content are never printed.
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
export CARGO_INCREMENTAL=0

TMP="$(mktemp -d "${TMPDIR:-/tmp}/lattice-p4-gate.XXXXXX")"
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
  grep -hE "^test result|^Test Files|^ +Tests |^[0-9]+ passed|svelte-check found|^AUDIT|^PASS|^FAIL" "$log" 2>/dev/null | head -n 12 | sed 's/^/   /' || true
}

in_tauri() { ( cd "$ROOT/src-tauri" && "$@" ); }

dependency_hygiene() {
  local d
  d="$(in_tauri cargo tree -d -p lattice 2>&1)" || return 1
  # exactly one reqwest 0.13.x in the whole tree, and no duplicate reqwest versions
  local all
  all="$(in_tauri cargo tree -p lattice 2>&1 | grep -oE 'reqwest v[0-9]+\.[0-9]+\.[0-9]+' | sort -u)"
  [ "$(echo "$all" | grep -c .)" = 1 ] || { echo "expected one reqwest version, got: $all"; return 1; }
  echo "$all" | grep -qE 'reqwest v0\.13\.' || { echo "reqwest is not 0.13.x: $all"; return 1; }
  if echo "$d" | grep -qE '^reqwest v'; then echo "duplicate reqwest present"; return 1; fi
  # no rmcp server feature in the brain client
  if in_tauri cargo tree -p brain-client -e features 2>&1 | grep -E 'rmcp feature "(server|transport-streamable-http-server)"'; then
    echo "rmcp server feature enabled"; return 1
  fi
  # no axum in the normal (non-dev) dependency graph of the app
  if in_tauri cargo tree -p lattice -e normal 2>&1 | grep -qE '(^|[^a-z-])axum v'; then
    echo "axum in lattice normal deps"; return 1
  fi
  echo "dependency hygiene ok"
}

surface_and_fixture_hygiene() {
  local n bad
  n="$(grep -c '^brain_' src-tauri/commands.list)"
  [ "$n" = 27 ] || { echo "expected 27 brain_ commands, found $n"; return 1; }
  bad="$(grep '^brain_' src-tauri/commands.list | grep -ci token || true)"
  [ "$bad" = 0 ] || { echo "$bad brain_ command names contain 'token'"; return 1; }
  if grep -rEq 'Bearer [A-Za-z0-9._~+/=-]{20,}' fixtures/brain; then
    echo "credential-looking string in fixtures/brain"; return 1
  fi
  echo "brain commands: $n, token-named: 0, fixture credential strings: 0"
}

BRAIN_SPECS=(e2e/brain-panel.spec.ts e2e/brain-connectors.spec.ts e2e/brain-search.spec.ts e2e/brain-pages-skills.spec.ts e2e/brain-remember.spec.ts)

step "cargo test --workspace" in_tauri cargo test --workspace
step "isolation suite (brain_isolation)" in_tauri cargo test -p lattice --test brain_isolation
step "acl_drift + no_secret_getter + brain_surface" in_tauri cargo test -p lattice --test acl_drift --test no_secret_getter --test brain_surface
step "cargo clippy -D warnings" in_tauri cargo clippy --workspace --all-targets -- -D warnings
step "pnpm test (unit, lint, boundary, audit:brain)" pnpm test
step "pnpm check (svelte-check)" pnpm check
step "audit-brain-isolation R1-R12" node scripts/audit-brain-isolation.mjs
# The first Playwright run against a cold vite dev server races dependency re-optimisation and can
# fail a spec on timing alone. Warm the server once (result ignored; the real steps below gate).
warm_vite() { pnpm exec playwright test e2e/brain-panel.spec.ts --reporter=line >/dev/null 2>&1 || true; return 0; }
step "warm dev server (non-gating)" warm_vite
step "playwright brain specs" pnpm exec playwright test "${BRAIN_SPECS[@]}" --reporter=list --retries=1
step "playwright full regression" pnpm exec playwright test --reporter=list --retries=1
step "negative controls (7 mutations)" bash scripts/run-negative-controls.sh
step "dependency hygiene" dependency_hygiene
step "command surface + fixture secret grep" surface_and_fixture_hygiene

echo
echo "== Phase 4 gate =="
for i in "${!NAMES[@]}"; do printf '  %-4s %s\n' "${RESULTS[$i]}" "${NAMES[$i]}"; done
if [ "$FAILED" = 0 ]; then echo "PHASE 4 GATE: PASS"; else echo "PHASE 4 GATE: FAIL"; fi
exit "$FAILED"
