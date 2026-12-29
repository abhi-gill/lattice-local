#!/usr/bin/env bash
# Update-loop E2E (plan 00-10; DIST-02 mechanics, DIST-03 rejection evidence).
# usage: e2e-update-loop.sh [scenario|all] [--workdir DIR]
# scenarios: happy | downgrade-signed-version | downgrade-legacy-signature | honest-older | tampered | wrong-key
#
# NOTE: builds are minisign-signed with THROWAWAY keys but NOT Apple-signed/notarized (D-02). This validates
# signature verification, version enforcement and bundle replacement, NOT Gatekeeper/notarization.
set -euo pipefail

SCENARIO="all"
WORK="./e2e-work"
while [ $# -gt 0 ]; do
  case "$1" in
    --workdir) WORK="$2"; shift 2 ;;
    *) SCENARIO="$1"; shift ;;
  esac
done

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$WORK"
WORK="$(cd "$WORK" && pwd)"
ART="$WORK/artifacts"
INSTALL="$WORK/install"
FEED="$WORK/feed"
OUT="$WORK/out.json"
VOUT="$WORK/version.json"
SERVER_PID=""

cleanup() { [ -n "$SERVER_PID" ] && kill "$SERVER_PID" 2>/dev/null || true; }
trap cleanup EXIT

if [ ! -f "$ART/index.json" ]; then
  "$ROOT/scripts/e2e/build-variants.sh" "$WORK"
fi

plist_version() { /usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$INSTALL/Lattice.app/Contents/Info.plist"; }
json_field() { node -e 'const j=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")); const v=j[process.argv[2]]; console.log(v===null||v===undefined?"":v)' "$1" "$2"; }

reset_install() {
  rm -rf "$INSTALL" "$FEED" "$OUT" "$VOUT"
  mkdir -p "$INSTALL" "$FEED"
  cp -R "$ART/$1/Lattice.app" "$INSTALL/Lattice.app"
  cp -R "$ART/0.0.1" "$FEED/0.0.1"
  cp -R "$ART/0.0.2" "$FEED/0.0.2"
  rm -rf "$FEED/0.0.1/Lattice.app" "$FEED/0.0.2/Lattice.app"
  cp "$ART/index.json" "$FEED/index.json"
}

run_selftest() {
  rm -f "$OUT"
  LATTICE_SELFTEST_OUT="$OUT" "$INSTALL/Lattice.app/Contents/MacOS/lattice" --update-selftest >"$WORK/selftest.log" 2>&1 &
  local pid=$! waited=0
  while kill -0 "$pid" 2>/dev/null; do
    if [ "$waited" -ge 120 ]; then kill "$pid" 2>/dev/null || true; echo "selftest timed out" >&2; return 1; fi
    sleep 1; waited=$((waited + 1))
  done
  [ -f "$OUT" ] || { echo "no selftest output" >&2; return 1; }
}

report_version() {
  rm -f "$VOUT"
  LATTICE_VERSION_OUT="$VOUT" "$INSTALL/Lattice.app/Contents/MacOS/lattice" --report-version >/dev/null 2>&1 || true
  json_field "$VOUT" version
}

FAILED=0
run_scenario() {
  local s="$1" start expect_outcome expect_version
  case "$s" in
    happy) start=0.0.1; expect_outcome=updated; expect_version=0.0.2 ;;
    downgrade-signed-version) start=0.0.1; expect_outcome=rejected; expect_version=0.0.1 ;;
    downgrade-legacy-signature) start=0.0.1; expect_outcome=rejected; expect_version=0.0.1 ;;
    honest-older) start=0.0.2; expect_outcome=no-update; expect_version=0.0.2 ;;
    tampered) start=0.0.1; expect_outcome=rejected; expect_version=0.0.1 ;;
    wrong-key) start=0.0.1; expect_outcome=rejected; expect_version=0.0.1 ;;
    *) echo "unknown scenario $s" >&2; exit 2 ;;
  esac
  reset_install "$start"
  node "$ROOT/scripts/e2e/make-manifest.mjs" "$s" "$FEED"
  node "$ROOT/scripts/e2e/serve.mjs" "$FEED" 8787 >"$WORK/server-$s.log" 2>&1 &
  SERVER_PID=$!
  sleep 1

  local ok=1 outcome="" got="" detail=""
  if run_selftest; then
    outcome="$(json_field "$OUT" outcome)"
    [ "$outcome" = "$expect_outcome" ] || { ok=0; detail="outcome=$outcome expected $expect_outcome ($(json_field "$OUT" error))"; }
  else
    ok=0; detail="selftest failed"
  fi
  if [ "$s" = happy ]; then
    got="$(report_version)"
    # Unsigned (D-02) debug bundles carry only a linker ad-hoc signature, so strict `codesign --verify` fails even
    # on a pristine build. Instead require the updated bundle to be byte-identical to the pristine 0.0.2 build
    # (so the ad-hoc signature is intact) and the signature to still be readable.
    diff -r "$ART/0.0.2/Lattice.app" "$INSTALL/Lattice.app" >"$WORK/bundle-diff.log" 2>&1 || { ok=0; detail="$detail updated bundle differs from pristine 0.0.2"; }
    codesign -d "$INSTALL/Lattice.app" >"$WORK/codesign.log" 2>&1 || { ok=0; detail="$detail codesign -d failed"; }
  else
    got="$(plist_version)"
  fi
  [ "$got" = "$expect_version" ] || { ok=0; detail="$detail version=$got expected $expect_version"; }

  kill "$SERVER_PID" 2>/dev/null || true; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""
  if [ "$ok" = 1 ]; then
    echo "PASS $s (outcome=$outcome, installed version=$got)"
  else
    echo "FAIL $s ($detail; installed version=$got)"
    FAILED=1
  fi
}

if [ "$SCENARIO" = all ]; then
  for s in happy downgrade-signed-version downgrade-legacy-signature honest-older tampered wrong-key; do run_scenario "$s"; done
else
  run_scenario "$SCENARIO"
fi
exit "$FAILED"
