#!/usr/bin/env bash
# Builds the 0.0.1 ("old") and 0.0.2 ("new") e2e bundles with THROWAWAY minisign keys (plan 00-10).
# usage: build-variants.sh <workdir>
# Output: <workdir>/artifacts/{0.0.1,0.0.2,0.0.2/wrong,0.0.2/tampered} and <workdir>/artifacts/index.json
set -euo pipefail

WORK="${1:?usage: build-variants.sh <workdir>}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
mkdir -p "$WORK"
WORK="$(cd "$WORK" && pwd)"
KEYS="$WORK/keys"
ART="$WORK/artifacts"
rm -rf "$KEYS" "$ART"
mkdir -p "$KEYS" "$ART"

# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env"

HOST="$(rustc -vV | sed -n 's/^host: //p')"
case "$HOST" in
  aarch64-apple-darwin) TARGET="darwin-aarch64" ;;
  x86_64-apple-darwin) TARGET="darwin-x86_64" ;;
  *) echo "unsupported host $HOST" >&2; exit 1 ;;
esac

cd "$ROOT"
# Throwaway key pairs: right key (signs the app) and a wrong key (scenario D). Generated per run.
pnpm tauri signer generate -w "$KEYS/e2e.key" -p "" --ci >/dev/null
pnpm tauri signer generate -w "$KEYS/e2e-wrong.key" -p "" --ci >/dev/null
PUBKEY="$(cat "$KEYS/e2e.key.pub")"

OVERLAY_SRC="$ROOT/src-tauri/tauri.e2e.conf.json"
BUNDLE_DIR="$ROOT/src-tauri/target/debug/bundle/macos"

build_version() {
  local version="$1"
  local overlay="$WORK/overlay-$version.json"
  VERSION="$version" PUBKEY="$PUBKEY" node -e '
    const fs = require("fs");
    const txt = fs.readFileSync(process.argv[1], "utf8").split("__E2E_PUBKEY__").join(process.env.PUBKEY);
    const j = JSON.parse(txt);
    j.version = process.env.VERSION;
    // Inversion-check knob (plan 00-10): E2E_REQUIRE_SIGNED_VERSION=false proves the downgrade scenario can fail.
    if (process.env.E2E_REQUIRE_SIGNED_VERSION === "false") j.plugins.updater.requireSignedVersion = false;
    fs.writeFileSync(process.argv[2], JSON.stringify(j, null, 2));
  ' "$OVERLAY_SRC" "$overlay"

  rm -rf "$BUNDLE_DIR/Lattice.app" "$BUNDLE_DIR/Lattice.app.tar.gz" "$BUNDLE_DIR/Lattice.app.tar.gz.sig"
  TAURI_SIGNING_PRIVATE_KEY="$(cat "$KEYS/e2e.key")" TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" \
    pnpm tauri build --debug --bundles app --features e2e --config "$overlay"

  local dest="$ART/$version"
  mkdir -p "$dest"
  cp -R "$BUNDLE_DIR/Lattice.app" "$dest/Lattice.app"
  cp "$BUNDLE_DIR/Lattice.app.tar.gz" "$BUNDLE_DIR/Lattice.app.tar.gz.sig" "$dest/"

  # Pitfall 2: the signature trusted comment must carry the signed version.
  if ! base64 -d < "$dest/Lattice.app.tar.gz.sig" | grep -q 'version:'; then
    echo "FATAL: signature for $version lacks a signed 'version:' trusted comment (need CLI >= 2.12.0)" >&2
    exit 1
  fi
}

build_version 0.0.1
build_version 0.0.2

# Scenario D artifact: 0.0.2 tarball signed with the wrong key.
mkdir -p "$ART/0.0.2/wrong" "$ART/0.0.2/tampered"
cp "$ART/0.0.2/Lattice.app.tar.gz" "$ART/0.0.2/wrong/Lattice.app.tar.gz"
pnpm tauri signer sign -f "$KEYS/e2e-wrong.key" -p "" "$ART/0.0.2/wrong/Lattice.app.tar.gz" >/dev/null

# Downgrade-bypass artifact: the 0.0.1 tarball re-signed with the RIGHT key but without --app-version, i.e. a
# legacy signature carrying no signed version. Only requireSignedVersion=true rejects it (MissingSignedVersion).
mkdir -p "$ART/0.0.1/legacy"
cp "$ART/0.0.1/Lattice.app.tar.gz" "$ART/0.0.1/legacy/Lattice.app.tar.gz"
pnpm tauri signer sign -f "$KEYS/e2e.key" -p "" "$ART/0.0.1/legacy/Lattice.app.tar.gz" >/dev/null
if base64 -d < "$ART/0.0.1/legacy/Lattice.app.tar.gz.sig" | grep -q 'version:'; then
  echo "FATAL: legacy signature unexpectedly carries a version" >&2; exit 1
fi

# Scenario C artifact: one byte flipped after signing (signature of the original is reused in the manifest).
node -e '
  const fs = require("fs");
  const b = fs.readFileSync(process.argv[1]);
  b[Math.floor(b.length / 2)] ^= 0xff;
  fs.writeFileSync(process.argv[2], b);
' "$ART/0.0.2/Lattice.app.tar.gz" "$ART/0.0.2/tampered/Lattice.app.tar.gz"

BASE="http://127.0.0.1:8787"
ART="$ART" TARGET="$TARGET" BASE="$BASE" node -e '
  const fs = require("fs");
  const sig = (p) => fs.readFileSync(p, "utf8").trim();
  const A = process.env.ART, B = process.env.BASE;
  const idx = {
    target: process.env.TARGET,
    v1: { url: `${B}/0.0.1/Lattice.app.tar.gz`, signature: sig(`${A}/0.0.1/Lattice.app.tar.gz.sig`) },
    v2: { url: `${B}/0.0.2/Lattice.app.tar.gz`, signature: sig(`${A}/0.0.2/Lattice.app.tar.gz.sig`) },
    legacy: { url: `${B}/0.0.1/legacy/Lattice.app.tar.gz`, signature: sig(`${A}/0.0.1/legacy/Lattice.app.tar.gz.sig`) },
    wrong: { url: `${B}/0.0.2/wrong/Lattice.app.tar.gz`, signature: sig(`${A}/0.0.2/wrong/Lattice.app.tar.gz.sig`) },
    tampered: { url: `${B}/0.0.2/tampered/Lattice.app.tar.gz`, signature: sig(`${A}/0.0.2/Lattice.app.tar.gz.sig`) },
  };
  fs.writeFileSync(`${A}/index.json`, JSON.stringify(idx, null, 2));
'
echo "variants built in $ART (target $TARGET)"
