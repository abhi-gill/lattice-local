#!/usr/bin/env bash
# Create a persistent, local self-signed Code Signing certificate in the macOS login keychain so
# rebuilt copies of Lattice.app keep the same stable code signature across rebuilds.
#
# Why: ad-hoc signing (`-`) changes the app's CDHash on every build, causing macOS Keychain to
# forget "Always Allow" and re-prompt for your password on every update. Signing with one stable
# local certificate lets macOS Keychain remember "Always Allow" permanently across rebuilds,
# without needing a paid Apple Developer account.
#
# Usage:
#   pnpm mac:signing:setup
#   LATTICE_SIGNING_IDENTITY="My Cert" bash scripts/setup-mac-signing.sh
set -euo pipefail

IDENTITY="${LATTICE_SIGNING_IDENTITY:-Lattice Local Dev}"
LOGIN_KC="$HOME/Library/Keychains/login.keychain-db"

say() { printf '\033[1m==>\033[0m %s\n' "$*"; }
die() { echo "error: $*" >&2; exit 1; }

[[ "$(uname)" == "Darwin" ]] || die "macOS only"
command -v openssl >/dev/null || die "openssl not found"
command -v security >/dev/null || die "security CLI not found"
[[ -f "$LOGIN_KC" ]] || die "login keychain not found at $LOGIN_KC"

if security find-identity -v -p codesigning "$LOGIN_KC" 2>/dev/null | grep -Fq "\"${IDENTITY}\""; then
  say "Signing identity \"${IDENTITY}\" is already installed and trusted."
  exit 0
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
chmod 700 "$TMP"

CONF="$TMP/cert.cnf"
KEY="$TMP/key.pem"
CERT="$TMP/cert.pem"
P12="$TMP/cert.p12"
PASS="$(openssl rand -hex 24)"

cat > "$CONF" <<EOF
[ req ]
default_bits       = 2048
distinguished_name = dn
x509_extensions    = v3_code_sign
prompt             = no

[ dn ]
CN = ${IDENTITY}

[ v3_code_sign ]
basicConstraints = critical, CA:false
keyUsage         = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
subjectKeyIdentifier = hash
EOF

say "Generating 10-year self-signed Code Signing certificate \"${IDENTITY}\"…"
openssl req -x509 -newkey rsa:2048 -nodes -sha256 -days 3650 \
  -keyout "$KEY" -out "$CERT" -config "$CONF" >/dev/null 2>&1

# macOS `security import` expects legacy PKCS#12 algorithms on OpenSSL 3.
if openssl pkcs12 -help 2>&1 | grep -q -- '-legacy'; then
  openssl pkcs12 -export -legacy -inkey "$KEY" -in "$CERT" -out "$P12" -passout "pass:${PASS}" >/dev/null 2>&1
else
  openssl pkcs12 -export -inkey "$KEY" -in "$CERT" -out "$P12" -passout "pass:${PASS}" >/dev/null 2>&1
fi

say "Importing certificate into login keychain (allowing codesign access)…"
security import "$P12" -k "$LOGIN_KC" -P "$PASS" -T /usr/bin/codesign -T /usr/bin/security >/dev/null

say "Trusting \"${IDENTITY}\" for Code Signing (macOS will ask for Touch ID / password once)…"
security add-trusted-cert -r trustRoot -p codeSign -k "$LOGIN_KC" "$CERT"

if security find-identity -v -p codesigning "$LOGIN_KC" 2>/dev/null | grep -Fq "\"${IDENTITY}\""; then
  say "Done! \"${IDENTITY}\" is ready. Future 'pnpm mac:install' builds will sign with it automatically."
else
  die "certificate imported, but 'security find-identity -v -p codesigning' did not list \"${IDENTITY}\" as valid"
fi
