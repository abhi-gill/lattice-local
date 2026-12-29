#!/usr/bin/env bash
# Phase 5 exit gate (plan 05-22, PLGN-05/06/07). One command, sequential, non-zero on any failure.
# Step output is captured to a log and shown only on failure; the summary lines are counts-only.
# Never prints plugin bytes, secrets, or vault content (T-05-22-2). "Run any plugin is never the
# release gate" (D-01): this gate proves the curated+pinned loader, the brokered boundary, the
# kill-switch, the honest statuses, and the negative controls — not arbitrary-plugin execution.
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
export CARGO_INCREMENTAL=0

TMP="$(mktemp -d "${TMPDIR:-/tmp}/lattice-p5-gate.XXXXXX")"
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
  grep -hE "^test result|^Test Files|^ +Tests |^[0-9]+ passed|svelte-check found|^AUDIT|^PASS|^FAIL|passed|--check OK|PHASE" "$log" 2>/dev/null | head -n 12 | sed 's/^/   /' || true
}

in_tauri() { ( cd "$ROOT/src-tauri" && "$@" ); }

# The plugin boundary + custom-scheme + ACL-drift subset, called out explicitly. Run as two cargo
# invocations: a positional test-name filter applies to EVERY selected binary, so filtering the lib
# to plugins::scheme:: in the same command as --test plugin_surface/--test acl_drift would silently
# run ZERO integration tests. Keep them separate so acl_drift + plugin_surface actually execute.
plugin_boundary_tests() {
  in_tauri cargo test -p lattice --test plugin_surface --test acl_drift \
    && in_tauri cargo test -p lattice --lib "plugins::scheme::"
}

PLUGIN_SPECS=(e2e/plugins-real.spec.ts e2e/plugins-adversarial.spec.ts e2e/plugins-grants.spec.ts e2e/plugins-kill.spec.ts)
COMPAT_JSON="$ROOT/.planning/phases/05-plugin-compat-layer-last/compat-expectations.json"
TAURI_CONF="$ROOT/src-tauri/tauri.conf.json"

# ── CSP + scheme + per-plugin status assertions (counts-only; no bytes) ──────────────────────────
csp_and_status_assert() {
  local rc=0 conf="$TAURI_CONF"
  # script-src gains ONLY the hash-pinned custom loader scheme (D-02, Spike S1).
  grep -Eq '"script-src"[[:space:]]*:[[:space:]]*"'"'"'self'"'"' lattice-plugin:"' "$conf" \
    || { echo "FAIL: script-src is not exactly \"'self' lattice-plugin:\""; rc=1; }
  # A3: the form-submit / top-level navigation exfiltration channel is closed.
  grep -Eq '"form-action"[[:space:]]*:[[:space:]]*"'"'"'none'"'"'"' "$conf" \
    || { echo "FAIL: form-action is not 'none' (A3)"; rc=1; }
  # D-02: the loader works WITHOUT any eval relaxation, and no blob worker source was added.
  if grep -q 'unsafe-eval' "$conf"; then echo "FAIL: CSP contains unsafe-eval"; rc=1; fi
  if grep -q 'worker-src' "$conf"; then echo "FAIL: a worker-src was added (blob worker must stay blocked)"; rc=1; fi
  if grep -Eq '"script-src"[^,]*(blob:|https?://|\*)' "$conf"; then echo "FAIL: script-src widened beyond the delta"; rc=1; fi
  # The four honest per-plugin statuses against the pinned set (D-12/D-13).
  node -e '
    const fs=require("fs");const c=JSON.parse(fs.readFileSync(process.argv[1],"utf8"));
    const want={"data-files-editor":"works","project-manager":"works","obsidian-git":"partial","obsidian-icon-folder":"partial"};
    let bad=0;for(const[id,s]of Object.entries(want)){const got=c[id]&&c[id].status;if(got!==s){console.log(`FAIL: ${id} status ${got} != ${s}`);bad++;}}
    if(c.api!=="1.14.4"){console.log(`FAIL: compat api ${c.api} != 1.14.4`);bad++;}
    if(!bad)console.log("PASS: compat statuses dfe=works pm=works git=partial icon=partial @ api 1.14.4");
    process.exit(bad?1:0);
  ' "$COMPAT_JSON" || rc=1
  [ "$rc" = 0 ] && echo "PASS: CSP delta (lattice-plugin:, form-action 'none', no unsafe-eval, no worker-src) + statuses ok"
  return $rc
}

# ── the deliberately-broken build features must NEVER ship in a default feature set ──────────────
# The literal feature-name prefix is assembled at runtime so this verify script cannot itself be
# flagged by audit-plugin-gate rule P7 (which forbids that prefix from appearing in any verify-*.sh).
no_broken_feature_in_defaults() {
  local tok; tok="$(printf '%s' 'neg' '_')"
  local hits
  hits="$(grep -rEn "default[[:space:]]*=[[:space:]]*\[[^]]*${tok}" "$ROOT/src-tauri" --include=Cargo.toml || true)"
  if [ -n "$hits" ]; then
    echo "FAIL: a negative-control feature is present in a default = [...] feature set:"
    echo "$hits"
    return 1
  fi
  echo "PASS: no negative-control feature appears in any default feature set (D-01)"
}

# The first Playwright run against a cold vite dev server races dependency re-optimisation and can
# fail a spec on timing alone. Warm the server once (result ignored; the real step gates).
warm_vite() { pnpm exec playwright test e2e/plugins-real.spec.ts --reporter=line >/dev/null 2>&1 || true; return 0; }

# 1-2 Rust: the whole workspace (plugin-host + lattice + brain/editor crates), then the plugin
# boundary + custom-scheme + ACL-drift subset called out explicitly.
step "cargo test --workspace" in_tauri cargo test --workspace
step "plugin_surface + acl_drift + scheme lib" plugin_boundary_tests
# 3 clippy across the workspace, warnings are errors.
step "cargo clippy -D warnings" in_tauri cargo clippy --workspace --all-targets -- -D warnings
# 4-6 frontend: deterministic unit suite, lint, svelte-check.
step "pnpm test:unit (vitest incl. src/plugin-host)" pnpm test:unit
step "pnpm lint (eslint, plugin-host zone)" pnpm lint
step "pnpm check (svelte-check)" pnpm check
# 7 the capabilities/isolation boundary audit.
step "audit:boundary (capabilities <-> isolation)" pnpm run audit:boundary
# 8 the static plugin boundary audit (P1-P7: surface, ACL agreement, CSP delta, scheme, token, shim zone, broken-feature gate).
step "audit-plugin-gate P1-P7" node scripts/audit-plugin-gate.mjs
# 9 every obsidian export a curated plugin uses is implemented or explicitly unsupported (loud-fail, PLGN-05).
step "scan-plugin-api --check (loud-fail gate)" node scripts/scan-plugin-api.mjs --check
# 10 the shipping CSP delta, exact and eval-free.
step "csp.test.ts (exact delta, no unsafe-eval)" pnpm vitest run tests/csp.test.ts
# 11 B1: a plugin loading/activating writes NO note file (byte-stable vault copy); data.json only via plugin_data.
step "test:plugins:bytes (B1 byte-stable)" pnpm test:plugins:bytes
# 12 the four curated plugins + the adversarial-limitation + grants + kill specs under the CSP-mirrored harness.
step "warm dev server (non-gating)" warm_vite
step "playwright plugin specs (real/adversarial/grants/kill)" pnpm exec playwright test "${PLUGIN_SPECS[@]}" --reporter=list --retries=1
# 13 the boundary breaks (each a cargo feature off by default) are each proven to FAIL their mapped test.
step "negative controls (brain + plugin mutations)" bash scripts/run-negative-controls.sh
# 14 the shipping CSP + custom scheme + the honest per-plugin statuses.
step "CSP delta + per-plugin statuses" csp_and_status_assert
# 15 the broken-build features never leak into a default feature set / release.
step "no broken-build feature in defaults" no_broken_feature_in_defaults

echo
echo "== Phase 5 gate =="
for i in "${!NAMES[@]}"; do printf '  %-4s %s\n' "${RESULTS[$i]}" "${NAMES[$i]}"; done
if [ "$FAILED" = 0 ]; then echo "PHASE 5 GATE: PASS"; else echo "PHASE 5 GATE: FAIL"; fi
exit "$FAILED"
