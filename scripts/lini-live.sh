#!/usr/bin/env bash
# lini-live.sh — non-intrusive live-drive harness for the lini editor (macOS only).
#
# Launches lini in the BACKGROUND (no focus steal — via the LINI_TEST_NOACTIVATE hook in
# crates/lini/src/main.rs), drives it by posting key events straight to its PID
# (CGEvent.postToPid, no focus needed), and screenshots ONLY its window (screencapture -l).
# Nothing here changes the frontmost app, so you can keep working while tests run.
#
# Requires: the controlling terminal must have Accessibility permission
# (System Settings -> Privacy & Security -> Accessibility). Keycodes are macOS virtual keycodes
# (e.g. a=0, c=8, tab=48, return=36, down=125, up=126, left=123, right=124).
#
# Usage:
#   scripts/lini-live.sh launch <file>                 # background-launch; prints windowID + pid
#   scripts/lini-live.sh key <pid> <keycode> [cmd shift opt ctrl]
#   scripts/lini-live.sh shot <windowID> <out.png>     # capture just lini's window
#   scripts/lini-live.sh read <pid>                    # Cmd-A Cmd-C, then print the buffer text
#   scripts/lini-live.sh kill
set -euo pipefail
DIR="$(cd "$(dirname "$0")" && pwd)"
WDRIVE="${TMPDIR:-/tmp}/lini-wdrive"   # compiled on demand, outside the repo
LINI="${LINI_BIN:-$DIR/../target/debug/lini}"

build_wdrive() {
  if [ ! -x "$WDRIVE" ] || [ "$DIR/wdrive.swift" -nt "$WDRIVE" ]; then
    swiftc -O "$DIR/wdrive.swift" -o "$WDRIVE"
  fi
}
pause() { osascript -e "delay ${1:-0.25}" >/dev/null 2>&1; }  # osascript delay, not `sleep`

case "${1:-}" in
  launch)
    build_wdrive
    LINI_TEST_NOACTIVATE=1 nohup "$LINI" "$2" >"${TMPDIR:-/tmp}/lini-live.log" 2>&1 &
    pause 2
    "$WDRIVE" list lini
    ;;
  key)
    build_wdrive; shift
    "$WDRIVE" key "$@"
    ;;
  shot)
    screencapture -l"$2" -o "$3"
    ;;
  read)
    build_wdrive
    "$WDRIVE" key "$2" 0 cmd; pause 0.2   # Cmd-A select all
    "$WDRIVE" key "$2" 8 cmd; pause 0.3   # Cmd-C copy
    pbpaste
    ;;
  kill)
    pkill -x lini || true
    ;;
  *)
    echo "usage: $0 launch <file> | key <pid> <keycode> [cmd shift opt ctrl] | shot <wid> <out> | read <pid> | kill" >&2
    exit 2
    ;;
esac
