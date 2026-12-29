#!/usr/bin/env bash
# Verify a Developer-ID signed, notarized, stapled macOS release (plan 00-11; DIST-01, assumption A4).
# usage: verify-signed-artifacts.sh <Lattice.app> <Lattice.dmg> <app.tar.gz.sig>
set -euo pipefail
APP="${1:?usage: verify-signed-artifacts.sh <app> <dmg> <sigfile>}"
DMG="${2:?missing dmg}"
SIG="${3:?missing sigfile}"

[ -d "$APP" ] || { echo "app bundle not found: $APP" >&2; exit 1; }
[ -f "$DMG" ] || { echo "dmg not found: $DMG" >&2; exit 1; }
[ -f "$SIG" ] || { echo ".sig not found: $SIG" >&2; exit 1; }

codesign --verify --deep --strict --verbose=2 "$APP"

INFO="$(codesign -dvv "$APP" 2>&1)"
echo "$INFO" | grep -E 'flags=.*runtime' >/dev/null || { echo "hardened runtime flag missing" >&2; exit 1; }
echo "$INFO" | grep -q 'Authority=Developer ID Application' || { echo "not signed with Developer ID Application" >&2; exit 1; }
echo "$INFO" | grep -q 'TeamIdentifier=' || { echo "TeamIdentifier missing" >&2; exit 1; }

xcrun stapler validate "$APP"
spctl --assess --type execute --verbose=4 "$APP"

# Updater signature trusted comment must carry version: (requireSignedVersion, Pitfall 2).
base64 -d < "$SIG" | grep -q 'version:' || { echo ".sig has no version: trusted comment" >&2; exit 1; }
echo "signed version present"

# The DMG must itself be notarized and stapled (assumption A4).
if ! { xcrun stapler validate "$DMG" && spctl --assess --type open --context context:primary-signature --verbose=4 "$DMG"; }; then
  echo "DMG not notarized: add DMG sign+notarize+staple step (assumption A4)" >&2
  exit 1
fi
echo "all signed-artifact checks passed"
