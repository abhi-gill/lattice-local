#!/bin/bash
# Install the ntfy-macos notifier (upstream laurentftech/ntfy-macos, pinned) on this Mac and keep it running.
#
#   scripts/install-ntfy-macos.sh              # build, install, start at login (safe to run again)
#   scripts/install-ntfy-macos.sh --dry-run    # print what it would do; change nothing, no network
#   scripts/install-ntfy-macos.sh --print-plist  # print the LaunchAgent plist and exit
#
# What it does: clones upstream at PIN_SHA into a temp dir, runs its build-app.sh, copies ntfy-macos.app to
# /Applications, links the binary to ~/.local/bin/ntfy-macos, and installs a per-user LaunchAgent that runs
# `ntfy-macos serve` at login. Running it again with the same pin changes nothing except a missing piece.
#
# It NEVER reads, writes, moves or deletes ~/.config/ntfy-macos/config.yml, and it never handles a token:
# Lattice writes the config, and the token is added by you with `ntfy-macos auth add`. The only thing it does with the
# config is test that the file exists ([ -f ]): with no config it installs the app and the link but NOT the LaunchAgent,
# because `ntfy-macos serve` with no config writes upstream's sample (public ntfy.sh topics) and loads it.
#
# Written for macOS bash 3.2 and zsh: no arrays, no associative arrays, no ${var,,}, no mapfile, no [[ ]] tricks.
# Test seams (used by tests/test-install-ntfy-macos.sh; leave unset on a real Mac): NTFY_APPS_DIR, NTFY_REPO_URL,
# NTFY_INSTALL_STATE_DIR, NTFY_ASSUME_DARWIN, NTFY_POLL_SLEEP, NTFY_RETRY_SLEEP.
set -eu

# --- the pin ---------------------------------------------------------------------------------------------
# Looked up read-only with `gh api repos/laurentftech/ntfy-macos/commits/HEAD` on 2026-11-13 (default branch main).
# Commit date 2026-11-10T22:40:31Z: "Merge pull request #10 from laurentftech/feat/global-notification-sound".
# To move the pin: look up a newer commit the same way, read its build-app.sh, edit these three lines and the
# ticket doc (docs/tickets/LCC-17-installer.md), then run this script again; it rebuilds when the pin changes.
PIN_SHA="53139b4b50c03143485f5f050043960adebe6c90"
PIN_DATE="2026-11-10"
PIN_CHECKED="2026-11-13"
REPO_URL="${NTFY_REPO_URL:-https://github.com/laurentftech/ntfy-macos.git}"

APP_NAME="ntfy-macos"
LABEL="local.lattice.ntfy-macos"
APPS_DIR="${NTFY_APPS_DIR:-/Applications}"
BIN_DIR="${HOME}/.local/bin"
AGENTS_DIR="${HOME}/Library/LaunchAgents"
LOG_FILE="${HOME}/Library/Logs/ntfy-macos-launchagent.log"
STATE_DIR="${NTFY_INSTALL_STATE_DIR:-${HOME}/.local/state/ntfy-macos-installer}"
APP_DEST="${APPS_DIR}/${APP_NAME}.app"
APP_BIN="${APP_DEST}/Contents/MacOS/${APP_NAME}"
LINK="${BIN_DIR}/${APP_NAME}"
PLIST="${AGENTS_DIR}/${LABEL}.plist"
MARKER="${STATE_DIR}/installed-commit"
CONFIG_PATH="${HOME}/.config/ntfy-macos/config.yml"
BREW_LABEL="homebrew.mxcl.ntfy-macos"
POLL_SLEEP="${NTFY_POLL_SLEEP:-0.5}"
RETRY_SLEEP="${NTFY_RETRY_SLEEP:-1}"

DRY=0
FORCE=0
AGENT=1
PRINT_PLIST=0

usage() {
  cat <<'EOF'
usage: install-ntfy-macos.sh [--dry-run] [--force] [--no-launchagent] [--print-plist] [-h|--help]

  --dry-run         print each step, change nothing, use no network
  --force           rebuild and reinstall even when the pinned commit is already installed
  --no-launchagent  build and install the app and the link, but do not install or load the LaunchAgent. A rebuild then
                    replaces the app bundle under a notifier that is already running: restart it yourself afterwards
  --print-plist     print the LaunchAgent plist text and exit

The LaunchAgent is installed and loaded only when the ntfy-macos config file exists (tested with [ -f ], never
read). With no config the app and the link are installed and the script tells you to write the config from Lattice
(Settings, Write Mac notifier config) and run it again.
EOF
}

for arg in "$@"; do
  case "$arg" in
    --dry-run) DRY=1 ;;
    --force) FORCE=1 ;;
    --no-launchagent) AGENT=0 ;;
    --print-plist) PRINT_PLIST=1 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "install-ntfy-macos: unknown option: $arg" >&2; usage >&2; exit 2 ;;
  esac
done

say() { printf '==> %s\n' "$*"; }
die() { printf 'install-ntfy-macos: %s\n' "$*" >&2; exit 1; }
warn() { printf 'install-ntfy-macos: WARNING: %s\n' "$*" >&2; }

# Run a command, or only print it under --dry-run.
run() {
  if [ "$DRY" = 1 ]; then
    printf '    would run: %s\n' "$*"
  else
    "$@"
  fi
}

# Escape &, < and > so a path is safe inside the plist's XML.
xml_escape() { printf '%s' "$1" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'; }

# The LaunchAgent: runs `ntfy-macos serve` at login in the GUI session. KeepAlive restarts it only after a crash
# (a non-zero exit), so quitting it from the menu bar sticks. It points at the app bundle's own binary, because
# notifications only work from inside the bundle.
plist_text() {
  bin_x="$(xml_escape "$APP_BIN")"
  log_x="$(xml_escape "$LOG_FILE")"
  cat <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>${LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>${bin_x}</string>
    <string>serve</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>ThrottleInterval</key>
  <integer>60</integer>
  <key>LimitLoadToSessionType</key>
  <string>Aqua</string>
  <key>StandardOutPath</key>
  <string>${log_x}</string>
  <key>StandardErrorPath</key>
  <string>${log_x}</string>
</dict>
</plist>
EOF
}

if [ "$PRINT_PLIST" = 1 ]; then
  plist_text
  exit 0
fi

# --- preflight -------------------------------------------------------------------------------------------
if [ "${NTFY_ASSUME_DARWIN:-}" != 1 ] && [ "$(uname)" != "Darwin" ]; then
  die "macOS only (this is $(uname))"
fi
command -v git >/dev/null 2>&1 || die "git not found"
UID_NUM="$(id -u)"
DOMAIN="gui/${UID_NUM}"

# The pinned package needs a Swift 6 toolchain (swift-tools-version 6.0, macOS 13+). Only a build needs it.
check_swift() {
  command -v swift >/dev/null 2>&1 || die "swift not found: install Xcode 16 or newer (or its Command Line Tools)"
  swift_major="$(swift --version 2>&1 | sed -n 's/.*[Ss]wift version \([0-9][0-9]*\)\..*/\1/p' | head -n 1)"
  case "$swift_major" in
    ''|*[!0-9]*) die "could not read the Swift version from 'swift --version'" ;;
  esac
  [ "$swift_major" -ge 6 ] || die "Swift $swift_major found; ntfy-macos at the pinned commit needs Swift 6 (Xcode 16 or newer)"
}

# launchctl bootout returns before the job is gone, and a bootstrap straight after it can fail (I/O error 5 or 37).
# So: bootout, then wait up to about 5 s until `launchctl print` no longer finds the label.
agent_stop() {
  launchctl bootout "${DOMAIN}/${LABEL}" >/dev/null 2>&1 || true
  waited=0
  while launchctl print "${DOMAIN}/${LABEL}" >/dev/null 2>&1; do
    waited=$((waited + 1))
    if [ "$waited" -gt 10 ]; then
      warn "${LABEL} still shows as loaded after about 5 s; trying to load it anyway"
      return 0
    fi
    sleep "$POLL_SLEEP"
  done
}

# Bootstrap, retry once after a short sleep, then fail naming the commands to run by hand.
agent_start() {
  if ! launchctl bootstrap "$DOMAIN" "$PLIST" >/dev/null 2>&1; then
    sleep "$RETRY_SLEEP"
    launchctl bootstrap "$DOMAIN" "$PLIST" ||
      die "launchctl bootstrap failed twice. The app and the plist are in place; run by hand: launchctl bootout ${DOMAIN}/${LABEL}; launchctl bootstrap ${DOMAIN} ${PLIST} && launchctl kickstart -k ${DOMAIN}/${LABEL}"
  fi
  launchctl kickstart -k "${DOMAIN}/${LABEL}" ||
    die "launchctl kickstart failed; run by hand: launchctl kickstart -k ${DOMAIN}/${LABEL}"
}

installed=""
[ -r "$MARKER" ] && installed="$(cat "$MARKER" 2>/dev/null || true)"

need_build=1
if [ "$FORCE" = 0 ] && [ "$installed" = "$PIN_SHA" ] && [ -x "$APP_BIN" ]; then
  need_build=0
fi

app_changed=0
if [ "$need_build" = 1 ]; then
  say "Building ${APP_NAME} at pinned commit ${PIN_SHA} (commit date ${PIN_DATE}, looked up ${PIN_CHECKED})"
  if [ "$DRY" = 1 ]; then
    printf '    would run: git init + fetch --depth 1 %s %s, checkout, verify HEAD, ./build-app.sh (in a temp dir)\n' "$REPO_URL" "$PIN_SHA"
    printf '    would run: copy %s.app to %s (replace in place)\n' "$APP_NAME" "$APPS_DIR"
  else
    check_swift
    work="$(mktemp -d "${TMPDIR:-/tmp}/ntfy-macos-install.XXXXXX")"
    trap 'rm -rf "$work"' EXIT
    trap 'exit 130' INT TERM HUP
    git -C "$work" init -q src
    git -C "$work/src" fetch -q --depth 1 "$REPO_URL" "$PIN_SHA"
    git -C "$work/src" checkout -q FETCH_HEAD
    got="$(git -C "$work/src" rev-parse HEAD)"
    [ "$got" = "$PIN_SHA" ] || die "fetched ${got}, expected the pinned ${PIN_SHA}; refusing to build"
    (cd "$work/src" && ./build-app.sh)
    built="$work/src/.build/release/${APP_NAME}.app"
    [ -x "$built/Contents/MacOS/${APP_NAME}" ] || die "build output not found: ${built}"

    if [ -d "$APP_DEST" ] && [ "$AGENT" = 1 ]; then
      # Stop the running notifier first so the bundle can be replaced; it is restarted below.
      agent_stop
    fi
    mkdir -p "$APPS_DIR" 2>/dev/null || true
    [ -w "$APPS_DIR" ] || die "${APPS_DIR} is not writable by you; run as an admin user (no sudo is used)"
    rm -rf "${APP_DEST}.new"
    if command -v ditto >/dev/null 2>&1; then ditto "$built" "${APP_DEST}.new"; else cp -R "$built" "${APP_DEST}.new"; fi
    rm -rf "$APP_DEST"
    mv "${APP_DEST}.new" "$APP_DEST"
    # Built locally, so not quarantined; clear the flag anyway in case the bundle was copied in.
    if command -v xattr >/dev/null 2>&1; then xattr -dr com.apple.quarantine "$APP_DEST" >/dev/null 2>&1 || true; fi
    mkdir -p "$STATE_DIR"
    printf '%s\n' "$PIN_SHA" >"$MARKER"
    app_changed=1
  fi
else
  say "Already installed at ${PIN_SHA}: nothing to build (--force rebuilds)"
fi

# --- the link in ~/.local/bin ----------------------------------------------------------------------------
if [ -L "$LINK" ] && [ "$(readlink "$LINK")" = "$APP_BIN" ]; then
  say "Link ${LINK} is already in place"
elif [ -e "$LINK" ] && [ ! -L "$LINK" ]; then
  die "${LINK} exists and is not a symlink; not touching it"
else
  say "Linking ${LINK} -> ${APP_BIN}"
  run mkdir -p "$BIN_DIR"
  run ln -sfn "$APP_BIN" "$LINK"
fi
case ":${PATH}:" in
  *":${BIN_DIR}:"*) ;;
  *) say "Note: ${BIN_DIR} is not on your PATH; add it to your shell profile to type ntfy-macos" ;;
esac

# --- the LaunchAgent -------------------------------------------------------------------------------------
if [ "$AGENT" = 0 ]; then
  say "Skipping the LaunchAgent (--no-launchagent)"
elif [ ! -f "$CONFIG_PATH" ]; then
  # Existence only: the file is never read. With no config, `ntfy-macos serve` writes upstream's sample (it subscribes
  # to public ntfy.sh topics) and loads it, which would break "never touch the config" through this script.
  say "No LaunchAgent yet: ~/.config/ntfy-macos/config.yml does not exist, and 'ntfy-macos serve' would write upstream's sample config (public ntfy.sh topics). Write the config from Lattice (Settings, Write Mac notifier config), then run this script again."
else
  # A Homebrew service would run a second `serve` next to this one and every notification would arrive twice.
  brew_running=0
  [ -f "${AGENTS_DIR}/${BREW_LABEL}.plist" ] && brew_running=1
  if [ "$DRY" = 0 ] && launchctl print "${DOMAIN}/${BREW_LABEL}" >/dev/null 2>&1; then brew_running=1; fi
  if [ "$brew_running" = 1 ]; then
    warn "a Homebrew ntfy-macos service (${BREW_LABEL}) exists: two notifiers would show every notification twice. Not touched; stop it with: brew services stop ntfy-macos"
  fi

  new_plist="$(plist_text)"
  plist_same=0
  if [ -f "$PLIST" ] && [ "$(cat "$PLIST")" = "$new_plist" ]; then plist_same=1; fi
  if [ "$plist_same" = 1 ]; then
    say "LaunchAgent plist ${PLIST} is already current"
  else
    say "Writing ${PLIST}"
    run mkdir -p "$AGENTS_DIR" "$(dirname "$LOG_FILE")"
    if [ "$DRY" = 0 ]; then printf '%s\n' "$new_plist" >"$PLIST"; chmod 644 "$PLIST"; fi
  fi

  loaded=0
  if [ "$DRY" = 0 ] && launchctl print "${DOMAIN}/${LABEL}" >/dev/null 2>&1; then loaded=1; fi

  if [ "$DRY" = 1 ]; then
    printf '    would run: launchctl bootout %s/%s (ignored when not loaded; waits up to 5 s), bootstrap %s %s (one retry), kickstart -k %s/%s\n' \
      "$DOMAIN" "$LABEL" "$DOMAIN" "$PLIST" "$DOMAIN" "$LABEL"
  elif [ "$plist_same" = 1 ] && [ "$loaded" = 1 ] && [ "$app_changed" = 0 ]; then
    say "LaunchAgent ${LABEL} is already loaded and running the current app"
  else
    say "Loading ${LABEL}"
    agent_stop
    agent_start
  fi
fi

say "Done. Config (never touched by this script): ~/.config/ntfy-macos/config.yml"
say "Next: Lattice writes the config; add your token yourself with: ntfy-macos auth add"
