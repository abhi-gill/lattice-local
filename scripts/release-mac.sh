#!/usr/bin/env bash
# Cut a versioned macOS release: bump the version, build Lattice.app + a DMG, tag, push, attach the
# DMG to a GitHub Release on this (private) repo, and install the same build locally.
#
#   pnpm mac:release patch        # 0.1.0 -> 0.1.1   (also: minor, major)
#   pnpm mac:release 0.4.0        # explicit version
#   pnpm mac:release --current    # release the version already in tauri.conf.json (first release)
#
# Needs: a clean working tree on main, `gh` logged in, Rust + pnpm. Releases stay private with the
# repo; download them with `gh release download vX.Y.Z -R <repo>` or from the GitHub UI.
set -euo pipefail

APP_NAME="Lattice"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CONF="$ROOT/src-tauri/tauri.conf.json"
say() { printf '\033[1m==>\033[0m %s\n' "$*"; }
die() { echo "error: $*" >&2; exit 1; }

[[ $# -eq 1 ]] || die "usage: release-mac.sh <patch|minor|major|X.Y.Z|--current>"
[[ "$(uname)" == "Darwin" ]] || die "macOS only"
# shellcheck disable=SC1091
[[ -f "$HOME/.cargo/env" ]] && source "$HOME/.cargo/env"
cd "$ROOT"

[[ "$(git branch --show-current)" == "main" ]] || die "release from main"
[[ -z "$(git status --porcelain)" ]] || die "working tree not clean — commit first"
gh auth status >/dev/null 2>&1 || die "gh is not logged in"
REPO="$(gh repo view --json nameWithOwner -q .nameWithOwner)"

CURRENT="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["version"])' "$CONF")"
NEW="$(python3 - "$CURRENT" "$1" <<'PY'
import re, sys
cur, arg = sys.argv[1], sys.argv[2]
ma, mi, pa = map(int, cur.split("."))
if arg == "--current": print(cur)
elif arg == "patch": print(f"{ma}.{mi}.{pa+1}")
elif arg == "minor": print(f"{ma}.{mi+1}.0")
elif arg == "major": print(f"{ma+1}.0.0")
elif re.fullmatch(r"\d+\.\d+\.\d+", arg): print(arg)
else: sys.exit("bad version: " + arg)
PY
)"
TAG="v$NEW"
# Resumable: a tag that already points at HEAD (e.g. you signed it yourself after a GPG prompt
# failed) is reused; a tag anywhere else is an error.
TAG_EXISTS=0
if git rev-parse -q --verify "refs/tags/$TAG" >/dev/null; then
  [[ "$(git rev-list -n1 "$TAG")" == "$(git rev-parse HEAD)" ]] || die "tag $TAG already exists on another commit"
  TAG_EXISTS=1
fi
gh release view "$TAG" -R "$REPO" >/dev/null 2>&1 && die "release $TAG already exists on $REPO"
PREV_TAG="$(git describe --tags --abbrev=0 2>/dev/null || true)"

say "Releasing ${APP_NAME} ${TAG} (was ${CURRENT}) to ${REPO}"

# 1. Version stamp — keep tauri.conf.json, Cargo.toml and package.json in lockstep.
python3 - "$NEW" <<'PY'
import json, re, sys
v = sys.argv[1]
p = "src-tauri/tauri.conf.json"; s = open(p).read()
s = re.sub(r'"version": "[^"]*"', f'"version": "{v}"', s, count=1)
assert json.loads(s)["version"] == v, "tauri.conf.json version not updated"
open(p, "w").write(s)
p = "src-tauri/Cargo.toml"; s = open(p).read()
s = re.sub(r'(?m)^(\[package\][^\[]*?^version = )"[^"]*"', lambda m: f'{m.group(1)}"{v}"', s, count=1)
open(p, "w").write(s)
p = "package.json"; s = open(p).read()
s = re.sub(r'"version": "[^"]*"', f'"version": "{v}"', s, count=1)
open(p, "w").write(s)
PY
(cd src-tauri && cargo update -p lattice --offline >/dev/null 2>&1 || cargo metadata --format-version 1 >/dev/null)

# 2. Build the app + DMG (no updater artifacts: those need the release signing key; see docs/UPDATER.md).
SIGN_ID="${LATTICE_SIGNING_IDENTITY:-}"
if [[ -z "$SIGN_ID" ]]; then
  if security find-identity -v -p codesigning 2>/dev/null | grep -Fq '"Lattice Local Dev"'; then
    SIGN_ID="Lattice Local Dev"
  else
    SIGN_ID="-"
  fi
fi
SIGN_JSON="$(python3 -c 'import json,sys; print(json.dumps({"bundle":{"createUpdaterArtifacts":False,"macOS":{"signingIdentity":sys.argv[1]}}}))' "$SIGN_ID")"
say "Building app + DMG (signing: ${SIGN_ID})…"
CI=true pnpm tauri build --bundles app,dmg --config "$SIGN_JSON"
DMG_DIR="$ROOT/src-tauri/target/release/bundle/dmg"
DMG="$(ls -t "$DMG_DIR"/"${APP_NAME}_${NEW}"_*.dmg 2>/dev/null | head -1)"
[[ -f "$DMG" ]] || die "DMG not found in $DMG_DIR"
hdiutil verify "$DMG" >/dev/null || die "DMG failed hdiutil verify"
SHA="$(shasum -a 256 "$DMG" | cut -d' ' -f1)"
say "Built $(basename "$DMG") ($(du -h "$DMG" | cut -f1), sha256 ${SHA:0:12}…)"

# 3. Commit the version stamp, tag, push.
if [[ -n "$(git status --porcelain)" ]]; then
  git add src-tauri/tauri.conf.json src-tauri/Cargo.toml src-tauri/Cargo.lock package.json
  git commit -q -m "chore(release): ${TAG}" -m "Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
fi
if [[ "$TAG_EXISTS" == 0 ]]; then
  # Honors your git config (tag.gpgSign): GPG may prompt for your key's passphrase here.
  git tag -a "$TAG" -m "${APP_NAME} ${TAG}" || die "could not create tag $TAG. If GPG signing failed, create it yourself: git tag -s $TAG -m '${APP_NAME} ${TAG}' — then re-run this command"
fi
say "Pushing main + ${TAG}…"
git push -q origin main
git push -q origin "$TAG"

# 4. GitHub Release with the DMG attached.
NOTES="$(mktemp)"
{
  echo "## ${APP_NAME} ${TAG}"
  echo
  echo "macOS (Apple Silicon) DMG — open it and drag **${APP_NAME}** to Applications, or run \`pnpm mac:install\` from a checkout."
  echo
  echo "- sha256: \`${SHA}\`"
  echo "- built from: \`$(git rev-parse --short HEAD)\`"
  echo
  echo "### Changes"
  if [[ -n "$PREV_TAG" ]]; then git log --no-merges --format='- %s (%h)' "${PREV_TAG}..HEAD"; else git log --no-merges --format='- %s (%h)' -20; fi
  echo
  echo "🤖 Generated with [Claude Code](https://claude.com/claude-code)"
} > "$NOTES"
gh release create "$TAG" "$DMG" -R "$REPO" --title "${APP_NAME} ${TAG}" --notes-file "$NOTES" --verify-tag
rm -f "$NOTES"
say "Released: $(gh release view "$TAG" -R "$REPO" --json url -q .url)"

# 5. Install the exact build we just released.
"$ROOT/scripts/install-mac.sh" --skip-build
