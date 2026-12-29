#!/usr/bin/env bash
# shellcheck disable=SC2016,SC2034,SC2317,SC2012  # the check() strings are eval'd on purpose; GNU ls/touch: this test runs on Linux
# Linux-runnable tests for scripts/install-ntfy-macos.sh: argument parsing, the LaunchAgent plist text and the
# idempotency checks, with git, launchctl, swift and id stubbed on PATH and every path under a temp HOME.
# Mac-only (not covered here): swift build and codesign inside upstream's build-app.sh, the real launchctl gui domain,
# writing /Applications, notification permission, and ntfy-macos itself. See docs/tickets/LCC-17-installer.md.
set -u
here="$(cd "$(dirname "$0")/../.." && pwd)"
script="$here/scripts/install-ntfy-macos.sh"
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
fails=0
ok()   { echo "ok   $1"; }
bad()  { echo "FAIL $1"; fails=$((fails+1)); }
check(){ if eval "$2"; then ok "$1"; else bad "$1"; fi; }
PIN="$(sed -n 's/^PIN_SHA="\([0-9a-f]*\)"$/\1/p' "$script")"

stubs="$tmp/stubs"; mkdir -p "$stubs"
cat >"$stubs/id" <<'EOF'
#!/bin/sh
echo 501
EOF
cat >"$stubs/swift" <<'EOF'
#!/bin/sh
echo "swift-driver version: 1.0 Apple Swift version ${STUB_SWIFT_MAJOR:-6}.0.3 (swiftlang-6.0.3.1.10)"
EOF
cat >"$stubs/launchctl" <<'EOF'
#!/bin/sh
# State in $STUB_STATE: "loaded" = our label is loaded; "lag" = how many more prints still find it after a bootout
# (an asynchronous bootout); "bfail" = bootstrap calls failed so far; "brew" = the Homebrew label is loaded.
echo "launchctl $*" >>"$STUB_LOG"
case "$1" in
  print)
    case "$2" in */homebrew.mxcl.ntfy-macos) [ -f "$STUB_STATE/brew" ]; exit $? ;; esac
    if [ -f "$STUB_STATE/lag" ]; then
      n=$(cat "$STUB_STATE/lag")
      if [ "$n" -gt 0 ]; then n=$((n-1)); echo "$n" >"$STUB_STATE/lag"; [ "$n" -eq 0 ] && rm -f "$STUB_STATE/loaded" "$STUB_STATE/lag"; exit 0; fi
    fi
    [ -f "$STUB_STATE/loaded" ]; exit $? ;;
  bootout)
    if [ -n "${STUB_BOOTOUT_LAG:-}" ] && [ -f "$STUB_STATE/loaded" ]; then echo "$STUB_BOOTOUT_LAG" >"$STUB_STATE/lag"
    else rm -f "$STUB_STATE/loaded"; fi ;;
  bootstrap)
    [ -f "$STUB_STATE/loaded" ] && { echo "Bootstrap failed: 5: Input/output error" >&2; exit 5; }
    c=$(cat "$STUB_STATE/bfail" 2>/dev/null || echo 0)
    if [ "$c" -lt "${STUB_BOOTSTRAP_FAILS:-0}" ]; then echo $((c+1)) >"$STUB_STATE/bfail"; echo "Bootstrap failed: 5: Input/output error" >&2; exit 5; fi
    touch "$STUB_STATE/loaded" ;;
esac
exit 0
EOF
# git stub: `git -C D init -q src` makes a fake upstream tree whose build-app.sh builds a fake app bundle.
cat >"$stubs/git" <<'EOF'
#!/bin/sh
echo "git $*" >>"$STUB_LOG"
[ "$1" = "-C" ] || exit 0
dir="$2"; shift 2
case "$1" in
  init)
    mkdir -p "$dir/src"
    cat >"$dir/src/build-app.sh" <<'EOS'
#!/bin/sh
mkdir -p .build/release/ntfy-macos.app/Contents/MacOS
printf '#!/bin/sh\nexit 0\n' >.build/release/ntfy-macos.app/Contents/MacOS/ntfy-macos
chmod +x .build/release/ntfy-macos.app/Contents/MacOS/ntfy-macos
echo "build-app.sh ran" >>"$STUB_LOG"
EOS
    chmod +x "$dir/src/build-app.sh" ;;
  rev-parse) echo "${STUB_HEAD:-$PIN}" ;;
esac
exit 0
EOF
chmod +x "$stubs"/*

n=0
newenv() { n=$((n+1)); export HOME="$tmp/home$n"; mkdir -p "$HOME"
  export NTFY_APPS_DIR="$tmp/apps$n" STUB_LOG="$tmp/log$n" STUB_STATE="$tmp/state$n" PIN
  mkdir -p "$NTFY_APPS_DIR" "$STUB_STATE"; : >"$STUB_LOG"
  export NTFY_ASSUME_DARWIN=1 PATH="$stubs:$PATH" TMPDIR="$tmp" NTFY_POLL_SLEEP=0.01 NTFY_RETRY_SLEEP=0.01
  unset STUB_HEAD STUB_SWIFT_MAJOR STUB_BOOTOUT_LAG STUB_BOOTSTRAP_FAILS; }
# A dummy config so the LaunchAgent is installed. Its content is never read by the script; the tests only compare it.
cfg() { mkdir -p "$HOME/.config/ntfy-macos"; printf 'servers: []\n# dummy config, no token\n' >"$HOME/.config/ntfy-macos/config.yml"; }
runi() { bash "$script" "$@" >"$tmp/out" 2>"$tmp/err"; rc=$?; }
loglines() { grep -c "$1" "$STUB_LOG" 2>/dev/null || true; }

# --- static: shell dialect, syntax, shellcheck ---
check "bash -n" 'bash -n "$script"'
if command -v zsh >/dev/null 2>&1; then check "zsh -n" 'zsh -n "$script"'; else echo "skip zsh -n (zsh not installed here: Mac-only check)"; fi
if command -v shellcheck >/dev/null 2>&1; then check "shellcheck (bash)" 'shellcheck -s bash "$script"'; else echo "skip shellcheck (not installed)"; fi
check "no bash-4-only or non-portable constructs" '! grep -v "^#" "$script" | grep -qE "declare -A|local -A|mapfile|readarray|\$\{[A-Za-z_]+(,,|\^\^)|\$\{![A-Za-z_]|;;&|\|&|coproc"'
check "the pin is a full 40-char commit sha" '[ ${#PIN} -eq 40 ]'
check "pin date and lookup date recorded in the script" 'grep -q "^PIN_DATE=\"20" "$script" && grep -q "^PIN_CHECKED=\"20" "$script"'
cfg_uses() { grep -v "^#" "$1" | grep -n 'CONFIG_PATH\|config\.yml\|auth add\|token' | grep -v 'CONFIG_PATH="\${HOME}/\.config/ntfy-macos/config\.yml"' | grep -v 'elif \[ ! -f "\$CONFIG_PATH" \]' | grep -v 'say "' || true; }
check "the script only tests that the config exists ([ -f ]); it never reads, writes, moves or deletes it" '[ -z "$(cfg_uses "$script")" ]'
printf '%s\n' 'CONFIG_PATH="${HOME}/.config/ntfy-macos/config.yml"' 'elif [ ! -f "$CONFIG_PATH" ]; then' > "$tmp/ok.sh"
check "meta: the assignment and the existence test pass the narrowed check" '[ -z "$(cfg_uses "$tmp/ok.sh")" ]'
for bad in 'cat "$CONFIG_PATH"' 'printf x >"$CONFIG_PATH"' 'rm -f "$CONFIG_PATH"' 'cp "$CONFIG_PATH" "$CONFIG_PATH.bak"' 'grep url "$CONFIG_PATH"' 'echo hi > ~/.config/ntfy-macos/config.yml' '[ -r "$CONFIG_PATH" ]'; do
  printf '%s\n' "$bad" > "$tmp/bad.sh"
  check "meta: the narrowed check flags: $bad" '[ -n "$(cfg_uses "$tmp/bad.sh")" ]'
done
check "the plist asks launchd to throttle a crash loop" 'bash "$script" --print-plist | grep -A1 "<key>ThrottleInterval</key>" | grep -q "<integer>60</integer>"'

# --- argument parsing ---
newenv
runi --help;            check "--help exits 0 with usage" '[ $rc -eq 0 ] && grep -q "usage:" "$tmp/out"'
runi --bogus;           check "unknown option exits 2" '[ $rc -eq 2 ] && grep -q "unknown option" "$tmp/err"'
runi --print-plist;     check "--print-plist exits 0, prints plist, makes nothing" '[ $rc -eq 0 ] && grep -q "<plist" "$tmp/out" && [ -z "$(ls -A "$HOME")" ]'
check "plist: label, serve at load, restart only after a crash, GUI session" \
  'grep -q "<string>local.lattice.ntfy-macos</string>" "$tmp/out" && grep -q "<string>serve</string>" "$tmp/out" && grep -q "<key>RunAtLoad</key>" "$tmp/out" && grep -A1 "<key>SuccessfulExit</key>" "$tmp/out" | grep -q "<false/>" && grep -q "<string>Aqua</string>" "$tmp/out"'
check "plist: runs the binary inside the app bundle" 'grep -q "<string>$NTFY_APPS_DIR/ntfy-macos.app/Contents/MacOS/ntfy-macos</string>" "$tmp/out"'
check "plist is well-formed XML" 'python3 -c "import plistlib,sys; d=plistlib.load(open(sys.argv[1],\"rb\")); assert d[\"ProgramArguments\"][1]==\"serve\" and d[\"RunAtLoad\"] is True" "$tmp/out"'
NTFY_APPS_DIR="$tmp/a&b<c>" bash "$script" --print-plist >"$tmp/out2" 2>&1
check "plist escapes & < > in paths and stays valid XML" 'grep -q "a&amp;b&lt;c&gt;" "$tmp/out2" && python3 -c "import plistlib,sys; plistlib.load(open(sys.argv[1],\"rb\"))" "$tmp/out2"'
check "plist text names no token and no config path" '! grep -qi "token\|config" "$tmp/out"'

# --- platform and tools ---
env -u NTFY_ASSUME_DARWIN bash "$script" --dry-run >"$tmp/out" 2>"$tmp/err"; rc=$?
check "refuses off macOS (real uname here is not Darwin)" '[ "$(uname)" = Darwin ] || { [ $rc -eq 1 ] && grep -q "macOS only" "$tmp/err"; }'
STUB_SWIFT_MAJOR=5 runi;  check "Swift older than 6 is refused, nothing installed" '[ $rc -eq 1 ] && grep -q "Swift 5" "$tmp/err" && [ ! -e "$NTFY_APPS_DIR/ntfy-macos.app" ]'

# --- dry run ---
newenv
runi --dry-run
check "--dry-run exits 0, prints the plan, runs no git or launchctl, writes nothing" \
  '[ $rc -eq 0 ] && grep -q "would run" "$tmp/out" && [ ! -s "$STUB_LOG" ] && [ -z "$(ls -A "$HOME")" ] && [ -z "$(ls -A "$NTFY_APPS_DIR")" ]'

# --- first install, then idempotency ---
newenv
mkdir -p "$HOME/.config/ntfy-macos"; printf 'servers: []\n# dummy config, no token\n' >"$HOME/.config/ntfy-macos/config.yml"
touch -d "2001-02-03 04:05:06" "$HOME/.config/ntfy-macos/config.yml" 2>/dev/null || touch -t 200102030405.06 "$HOME/.config/ntfy-macos/config.yml"
cfg_before="$(cksum <"$HOME/.config/ntfy-macos/config.yml") $(ls -l --time-style=+%s "$HOME/.config/ntfy-macos/config.yml" 2>/dev/null | awk '{print $6}')"
runi
APP="$NTFY_APPS_DIR/ntfy-macos.app/Contents/MacOS/ntfy-macos"; PL="$HOME/Library/LaunchAgents/local.lattice.ntfy-macos.plist"
check "first run exits 0" '[ $rc -eq 0 ]'
check "fetched exactly the pinned commit, verified HEAD, ran build-app.sh" 'grep -q "fetch -q --depth 1 .* $PIN\$" "$STUB_LOG" && grep -q "rev-parse HEAD" "$STUB_LOG" && grep -q "build-app.sh ran" "$STUB_LOG"'
check "app copied, marker records the pin" '[ -x "$APP" ] && [ "$(cat "$HOME/.local/state/ntfy-macos-installer/installed-commit")" = "$PIN" ]'
check "binary symlinked into ~/.local/bin" '[ -L "$HOME/.local/bin/ntfy-macos" ] && [ "$(readlink "$HOME/.local/bin/ntfy-macos")" = "$APP" ]'
bash "$script" --print-plist >"$tmp/want.plist"
check "plist written and equal to --print-plist" '[ -f "$PL" ] && [ "$(cat "$PL")" = "$(cat "$tmp/want.plist")" ]'
check "launchctl: bootstrap then kickstart -k on the gui domain" \
  'grep -q "launchctl bootstrap gui/501 $PL" "$STUB_LOG" && grep -q "launchctl kickstart -k gui/501/local.lattice.ntfy-macos" "$STUB_LOG"'
check "no temp build dir left behind" '[ -z "$(ls -d "$tmp"/ntfy-macos-install.* 2>/dev/null)" ]'
cfg_after="$(cksum <"$HOME/.config/ntfy-macos/config.yml") $(ls -l --time-style=+%s "$HOME/.config/ntfy-macos/config.yml" 2>/dev/null | awk '{print $6}')"
check "config.yml is byte- and mtime-identical, nothing else created under ~/.config" '[ "$cfg_before" = "$cfg_after" ] && [ "$(find "$HOME/.config" -type f | wc -l)" -eq 1 ]'
check "no stubbed command was given the config path" '! grep -q "config" "$STUB_LOG"'

: >"$STUB_LOG"; plist_stat="$(ls -l --time-style=+%s%N "$PL" 2>/dev/null | awk '{print $6}')"
runi
check "second run exits 0, says it is current, builds nothing" '[ $rc -eq 0 ] && grep -q "Already installed" "$tmp/out" && grep -q "already in place" "$tmp/out" && grep -q "already current" "$tmp/out" && ! grep -q "git" "$STUB_LOG" && ! grep -q "build-app" "$STUB_LOG"'
check "second run does not reload the agent" '! grep -qE "launchctl (bootstrap|bootout|kickstart)" "$STUB_LOG" && grep -q "already loaded" "$tmp/out"'
check "second run leaves the plist file untouched" '[ "$(ls -l --time-style=+%s%N "$PL" 2>/dev/null | awk "{print \$6}")" = "$plist_stat" ]'

: >"$STUB_LOG"; rm -f "$PL"; runi
check "plist deleted: rewritten and reloaded, still no rebuild" '[ -f "$PL" ] && grep -q "launchctl bootstrap" "$STUB_LOG" && ! grep -q "build-app" "$STUB_LOG"'

: >"$STUB_LOG"; rm -f "$STUB_STATE/loaded"; runi
check "agent not loaded: bootstrapped again, no rebuild" '[ $rc -eq 0 ] && grep -q "launchctl bootstrap" "$STUB_LOG" && ! grep -q "build-app" "$STUB_LOG"'

: >"$STUB_LOG"; runi --force
check "--force rebuilds, stops the old agent, reinstalls, restarts" \
  '[ $rc -eq 0 ] && grep -q "build-app.sh ran" "$STUB_LOG" && grep -q "launchctl bootout" "$STUB_LOG" && grep -q "launchctl bootstrap" "$STUB_LOG" && grep -q "kickstart -k" "$STUB_LOG"'

: >"$STUB_LOG"; printf '0000000000000000000000000000000000000000\n' >"$HOME/.local/state/ntfy-macos-installer/installed-commit"; runi
check "an older recorded pin triggers a rebuild and updates the marker" '[ $rc -eq 0 ] && grep -q "build-app.sh ran" "$STUB_LOG" && [ "$(cat "$HOME/.local/state/ntfy-macos-installer/installed-commit")" = "$PIN" ]'

# --- no config: the app and the link are installed, the agent is not, and the script says what to do ---
newenv; runi
check "no config: app and link installed" '[ $rc -eq 0 ] && [ -x "$NTFY_APPS_DIR/ntfy-macos.app/Contents/MacOS/ntfy-macos" ] && [ -L "$HOME/.local/bin/ntfy-macos" ]'
check "no config: no plist, no LaunchAgents dir, and not one launchctl call" '[ ! -e "$HOME/Library/LaunchAgents" ] && ! grep -q launchctl "$STUB_LOG"'
check "no config: one line tells the user to write the config from Lattice and run again" '[ "$(grep -c "Write Mac notifier config" "$tmp/out")" = 1 ] && grep -q "run this script again" "$tmp/out"'
check "no config: the script did not create the config or its directory" '[ ! -e "$HOME/.config" ]'
cfg; : >"$STUB_LOG"; runi
check "then, with the config written, a second run installs and loads the agent without rebuilding" \
  '[ $rc -eq 0 ] && [ -f "$HOME/Library/LaunchAgents/local.lattice.ntfy-macos.plist" ] && grep -q "launchctl bootstrap" "$STUB_LOG" && grep -q "kickstart -k" "$STUB_LOG" && ! grep -q "build-app" "$STUB_LOG"'
check "the config written meanwhile is unchanged" '[ "$(cat "$HOME/.config/ntfy-macos/config.yml")" = "$(printf "servers: []\n# dummy config, no token")" ]'
newenv; runi --dry-run
check "--dry-run with no config prints the no-config line and nothing else changes" '[ $rc -eq 0 ] && grep -q "No LaunchAgent yet" "$tmp/out" && [ ! -s "$STUB_LOG" ] && [ -z "$(ls -A "$HOME")" ]'

# --- an asynchronous bootout and a failing first bootstrap ---
newenv; cfg; runi; : >"$STUB_LOG"
STUB_BOOTOUT_LAG=3 runi --force
check "slow bootout: waits until the label is gone, then bootstraps (the stub refuses a bootstrap while it is loaded)" \
  '[ $rc -eq 0 ] && [ "$(grep -c "launchctl print gui/501/local.lattice" "$STUB_LOG")" -ge 4 ] && [ "$(grep -c "launchctl bootstrap" "$STUB_LOG")" -ge 1 ] && ! grep -q "Bootstrap failed" "$tmp/err"'
newenv; cfg; : >"$STUB_LOG"
STUB_BOOTSTRAP_FAILS=1 runi
check "first bootstrap fails, the retry succeeds: exit 0, two bootstraps, then kickstart" \
  '[ $rc -eq 0 ] && [ "$(grep -c "launchctl bootstrap" "$STUB_LOG")" -eq 2 ] && grep -q "kickstart -k" "$STUB_LOG" && [ -f "$STUB_STATE/loaded" ]'
newenv; cfg; : >"$STUB_LOG"
STUB_BOOTSTRAP_FAILS=9 runi
check "bootstrap fails twice: exit 1 with the commands to run by hand, after exactly one retry, app left installed" \
  '[ $rc -eq 1 ] && [ "$(grep -c "launchctl bootstrap" "$STUB_LOG")" -eq 2 ] && grep -q "run by hand: launchctl bootout gui/501/local.lattice.ntfy-macos; launchctl bootstrap gui/501 " "$tmp/err" && ! grep -q "kickstart" "$STUB_LOG" && [ -x "$NTFY_APPS_DIR/ntfy-macos.app/Contents/MacOS/ntfy-macos" ]'
newenv; cfg; runi; : >"$STUB_LOG"; STUB_SWIFT_MAJOR=5 runi
check "a re-run with nothing to build does not need Swift (the version check only guards a build)" '[ $rc -eq 0 ] && grep -q "Already installed" "$tmp/out"'

# --- a Homebrew service is warned about and never touched ---
newenv; cfg; mkdir -p "$HOME/Library/LaunchAgents"; printf 'brew plist\n' >"$HOME/Library/LaunchAgents/homebrew.mxcl.ntfy-macos.plist"
sum_before="$(cksum <"$HOME/Library/LaunchAgents/homebrew.mxcl.ntfy-macos.plist")"; runi
check "Homebrew plist present: warns with 'brew services stop ntfy-macos', still exits 0, the plist is untouched" \
  '[ $rc -eq 0 ] && grep -q "brew services stop ntfy-macos" "$tmp/err" && [ "$(cksum <"$HOME/Library/LaunchAgents/homebrew.mxcl.ntfy-macos.plist")" = "$sum_before" ] && ! grep -q "gui/501/homebrew.*\(bootout\)" "$STUB_LOG"'
newenv; cfg; touch "$STUB_STATE/brew"; runi
check "Homebrew label loaded (launchctl print): warns, and never boots it out or restarts it" '[ $rc -eq 0 ] && grep -q "brew services stop ntfy-macos" "$tmp/err" && ! grep -E "(bootout|kickstart).*homebrew|bootstrap.*homebrew" "$STUB_LOG"'
newenv; cfg; runi
check "no Homebrew service: no warning" '! grep -qi "brew" "$tmp/err"'

# --- failure paths ---
newenv; STUB_HEAD=deadbeefdeadbeefdeadbeefdeadbeefdeadbeef runi
check "a fetched HEAD that is not the pin is refused; no app, no link, no plist" \
  '[ $rc -eq 1 ] && grep -q "expected the pinned" "$tmp/err" && [ ! -e "$NTFY_APPS_DIR/ntfy-macos.app" ] && [ ! -e "$HOME/.local/bin/ntfy-macos" ] && [ ! -e "$HOME/Library/LaunchAgents" ]'
newenv; mkdir -p "$HOME/.local/bin"; printf 'mine\n' >"$HOME/.local/bin/ntfy-macos"; runi
check "a real file at ~/.local/bin/ntfy-macos is refused and left alone" '[ $rc -eq 1 ] && grep -q "not a symlink" "$tmp/err" && [ "$(cat "$HOME/.local/bin/ntfy-macos")" = mine ]'
newenv; runi --no-launchagent
check "--no-launchagent installs the app and link but no plist and no launchctl" \
  '[ $rc -eq 0 ] && [ -x "$NTFY_APPS_DIR/ntfy-macos.app/Contents/MacOS/ntfy-macos" ] && [ ! -e "$HOME/Library/LaunchAgents" ] && ! grep -q launchctl "$STUB_LOG"'

echo; [ $fails -eq 0 ] && echo "all passed" || echo "$fails failed"; exit $((fails>0))
