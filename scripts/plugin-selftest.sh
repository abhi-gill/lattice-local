#!/usr/bin/env bash
# S1 app selftest runner (Phase 5, plan 05-01 Task 2; D-02). Launches the built app (compiled with
# `--features e2e`) with `--plugin-selftest`, which opens a hidden window in the REAL system WKWebView,
# loads a hash-pinned `<script src="lattice-plugin://...">` under the shipping CSP + the
# `script-src 'self' lattice-plugin:` delta, and writes a JSON result to LATTICE_SELFTEST_OUT.
#
# Reads `pass` from the JSON: exits 0 on PASS, non-zero on FAIL. This is the reusable real-WKWebView
# entrypoint later plans extend (e.g. 05-15 PM Temporal).
#
# usage: plugin-selftest.sh [path-to-lattice-binary]
#   default binary: src-tauri/target/debug/lattice   (build with: cargo build --features e2e)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="${1:-$ROOT/src-tauri/target/debug/lattice}"
OUT="$(mktemp -t lattice-plugin-selftest.XXXXXX.json)"
LOG="$(mktemp -t lattice-plugin-selftest.XXXXXX.log)"
cleanup() { rm -f "$OUT" "$LOG"; }
trap cleanup EXIT

if [ ! -x "$BIN" ]; then
  echo "lattice binary not found or not executable: $BIN" >&2
  echo "build it first: (cd src-tauri && CARGO_INCREMENTAL=0 cargo build --features e2e)" >&2
  exit 1
fi

rm -f "$OUT"
# W1 (05-15): include the project-manager Temporal case ONLY when its gitignored, hash-pinned fixture
# is present (fetched via `scripts/fetch-plugin-fixtures.mjs --from-vault ...`). Absent => clean skip.
PM_MAIN="$ROOT/fixtures/plugins/real/project-manager/main.js"
if [ -f "$PM_MAIN" ]; then
  export LATTICE_SELFTEST_PM_MAIN="$PM_MAIN"
  echo "including project-manager Temporal-fallback case: $PM_MAIN" >&2
else
  unset LATTICE_SELFTEST_PM_MAIN
  echo "project-manager fixture absent; skipping the W1 Temporal case" >&2
fi
LATTICE_SELFTEST_OUT="$OUT" "$BIN" --plugin-selftest >"$LOG" 2>&1 &
pid=$!
waited=0
while kill -0 "$pid" 2>/dev/null; do
  if [ "$waited" -ge 60 ]; then
    kill "$pid" 2>/dev/null || true
    echo "plugin selftest timed out" >&2
    cat "$LOG" >&2 || true
    exit 1
  fi
  sleep 1
  waited=$((waited + 1))
done

if [ ! -f "$OUT" ]; then
  echo "no selftest output written" >&2
  cat "$LOG" >&2 || true
  exit 1
fi

JSON="$(cat "$OUT")"
echo "$JSON"
node -e 'const j=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")); process.exit(j.pass===true?0:1)' "$OUT"
