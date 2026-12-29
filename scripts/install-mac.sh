#!/usr/bin/env bash
# Install or update Lattice on this Mac from the current checkout, and keep it in the Dock.
#
#   pnpm mac:install            # build, install to /Applications, pin to Dock, relaunch
#   pnpm mac:install --no-open  # same, but don't relaunch afterwards
#   scripts/install-mac.sh --skip-build   # install the last release build (used by release-mac.sh)
#
# Run it again whenever you want the installed app to pick up new code — it replaces the app in
# place (quitting the running copy first). Personal build: ad-hoc signed, no updater artifacts, so no
# signing key is needed. The in-app auto-updater (docs/UPDATER.md) is a separate, hosted path.
set -euo pipefail

APP_NAME="Lattice"
DEST="/Applications/${APP_NAME}.app"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OPEN_AFTER=1
BUILD=1
for arg in "$@"; do
  case "$arg" in
    --no-open) OPEN_AFTER=0 ;;
    --skip-build) BUILD=0 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

say() { printf '\033[1m==>\033[0m %s\n' "$*"; }

[[ "$(uname)" == "Darwin" ]] || { echo "macOS only" >&2; exit 1; }
# shellcheck disable=SC1091
[[ -f "$HOME/.cargo/env" ]] && source "$HOME/.cargo/env"
command -v cargo >/dev/null || { echo "cargo not found (install Rust via rustup)" >&2; exit 1; }

DEFAULT_LOCAL_SIGNING_IDENTITY="Lattice Local Dev"

resolve_signing_identity() {
  if [[ -n "${LATTICE_SIGNING_IDENTITY:-}" ]]; then
    printf '%s' "$LATTICE_SIGNING_IDENTITY"
    return 0
  fi
  if security find-identity -v -p codesigning 2>/dev/null | grep -Fq "\"${DEFAULT_LOCAL_SIGNING_IDENTITY}\""; then
    printf '%s' "$DEFAULT_LOCAL_SIGNING_IDENTITY"
    return 0
  fi
  printf '%s' "-"
}

cd "$ROOT"
if [[ "$BUILD" == 1 ]]; then
  SIGN_ID="$(resolve_signing_identity)"
  SIGN_JSON="$(python3 -c 'import json,sys; print(json.dumps({"bundle":{"createUpdaterArtifacts":False,"macOS":{"signingIdentity":sys.argv[1]}}}))' "$SIGN_ID")"
  if [[ "$SIGN_ID" == "-" ]]; then
    say "Building ${APP_NAME} (release, ad-hoc signed) from $(git rev-parse --short HEAD 2>/dev/null || echo 'working tree')…"
    say "Tip: run 'pnpm mac:signing:setup' once so macOS Keychain remembers 'Always Allow' across rebuilds."
  else
    say "Building ${APP_NAME} (release, signed with \"${SIGN_ID}\") from $(git rev-parse --short HEAD 2>/dev/null || echo 'working tree')…"
  fi
  # Local install builds skip the signed updater artifacts (they need the release signing key).
  pnpm tauri build --bundles app --config "$SIGN_JSON"
fi

BUILT="$ROOT/src-tauri/target/release/bundle/macos/${APP_NAME}.app"
[[ -d "$BUILT" ]] || { echo "build output not found: $BUILT" >&2; exit 1; }

if pgrep -xq "$APP_NAME" || pgrep -fq "${DEST}/Contents/MacOS/"; then
  say "Quitting the running ${APP_NAME}…"
  osascript -e "tell application \"${APP_NAME}\" to quit" >/dev/null 2>&1 || true
  for _ in $(seq 1 20); do
    pgrep -fq "${DEST}/Contents/MacOS/" || break
    sleep 0.5
  done
  pkill -f "${DEST}/Contents/MacOS/" 2>/dev/null || true
fi

say "Installing to ${DEST}…"
rm -rf "${DEST}.new"
ditto "$BUILT" "${DEST}.new"
rm -rf "$DEST"
mv "${DEST}.new" "$DEST"
# Locally built, so not quarantined — but clear it anyway in case the bundle was copied in.
xattr -dr com.apple.quarantine "$DEST" 2>/dev/null || true

if defaults read com.apple.dock persistent-apps 2>/dev/null | grep -q "${DEST}/"; then
  say "Already in the Dock."
else
  say "Pinning ${APP_NAME} to the Dock…"
  defaults write com.apple.dock persistent-apps -array-add \
    "<dict><key>tile-data</key><dict><key>file-data</key><dict><key>_CFURLString</key><string>file://${DEST}/</string><key>_CFURLStringType</key><integer>15</integer></dict></dict></dict>"
  killall Dock
fi

VERSION="$(defaults read "${DEST}/Contents/Info" CFBundleShortVersionString 2>/dev/null || echo '?')"
say "Installed ${APP_NAME} ${VERSION} ($(git rev-parse --short HEAD 2>/dev/null || echo 'local'))."

if [[ "$OPEN_AFTER" == 1 ]]; then
  open "$DEST"
fi
