#!/usr/bin/env bash
# S1 engine probe runner (Phase 5, plan 05-01 Task 1; D-02).
# Compiles scripts/webview-probe.swift into a scratch dir, runs it, and prints the single JSON line
# it emits: {temporal, customSchemeScriptRan, inlineScriptBlocked, csp}.
#
# Exits non-zero ONLY if the probe binary cannot be compiled or cannot run. `temporal:absent` is the
# EXPECTED result on the system WKWebView and is NOT an error (05-RESEARCH.md A9).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SRC="$ROOT/scripts/webview-probe.swift"
OUT_DIR="${TMPDIR:-/tmp}/lattice-webview-probe.$$"
mkdir -p "$OUT_DIR"
BIN="$OUT_DIR/webview-probe"
cleanup() { rm -rf "$OUT_DIR"; }
trap cleanup EXIT

if ! command -v swiftc >/dev/null 2>&1; then
  echo "swiftc not found — cannot run the WKWebView probe" >&2
  exit 1
fi

swiftc -O -framework Cocoa -framework WebKit -o "$BIN" "$SRC" >&2

JSON="$("$BIN")"
if [ -z "$JSON" ]; then
  echo "probe produced no output" >&2
  exit 1
fi
echo "$JSON"
