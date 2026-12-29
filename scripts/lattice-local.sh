#!/usr/bin/env bash
# Launch Lattice on macOS in local-only mode (local ~/herd-* herds and local brains only; zero SSH).
#
#   pnpm mac:local            # open a local-only Lattice window (uses -n so --args always applies)
#   pnpm mac:local --replace  # quit any running Lattice first, then launch in local-only mode
set -euo pipefail

APP_NAME="Lattice"
APP="/Applications/${APP_NAME}.app"
REPLACE=0
for arg in "$@"; do
  case "$arg" in
    --replace) REPLACE=1 ;;
    *) echo "usage: $0 [--replace]" >&2; exit 2 ;;
  esac
done

[[ "$(uname)" == "Darwin" ]] || { echo "macOS only" >&2; exit 1; }
[[ -d "$APP" ]] || { echo "${APP} not found — run: pnpm mac:install" >&2; exit 1; }

if [[ "$REPLACE" == 1 ]] && (pgrep -xq "$APP_NAME" || pgrep -fq "${APP}/Contents/MacOS/"); then
  osascript -e "tell application \"${APP_NAME}\" to quit" >/dev/null 2>&1 || true
  for _ in $(seq 1 20); do
    pgrep -fq "${APP}/Contents/MacOS/" || break
    sleep 0.25
  done
  pkill -f "${APP}/Contents/MacOS/" 2>/dev/null || true
fi

# -n guarantees macOS passes --local-only even if a normal Lattice instance is already open.
exec open -na "$APP" --args --local-only
