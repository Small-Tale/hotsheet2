#!/bin/bash
# HS2-V01C3H: collect bounded, sanitized SystemConfiguration events beside a native browser shard.
set -euo pipefail
output=$1
shift
mkdir -p "$(dirname "$output")"
: > "$output"
binary="${output}.observer"
observer_pid=
status_event() {
  printf '{"event":"%s","utc":"%s"}\n' "$1" "$(date -u +'%Y-%m-%dT%H:%M:%SZ')" >> "$output"
}
cleanup() {
  if [ -n "$observer_pid" ]; then
    if ! kill -0 "$observer_pid" 2>/dev/null; then status_event observer-exited-before-cleanup; fi
    kill "$observer_pid" 2>/dev/null || true
    wait "$observer_pid" 2>/dev/null || true
  fi
  rm -f "$binary"
  status_event observer-stopped
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if xcrun swiftc "$(dirname "$0")/macos-network-notifications.swift" -o "$binary" >/dev/null 2>&1; then
  "$binary" >> "$output" 2>/dev/null &
  observer_pid=$!
  # Wait for the subscription to be live before the browser starts, with a bounded fallback.
  for ((attempt=0; attempt<50; attempt++)); do
    if grep -q '"event":"ready"' "$output"; then break; fi
    if ! kill -0 "$observer_pid" 2>/dev/null; then break; fi
    sleep 0.1
  done
  if ! grep -q '"event":"ready"' "$output"; then
    status_event observer-not-ready
    kill "$observer_pid" 2>/dev/null || true
    wait "$observer_pid" 2>/dev/null || true
    observer_pid=
  fi
else
  status_event observer-compile-failed
fi
status_event browser-command-start
if "$@"; then result=0; else result=$?; fi
printf '{"event":"browser-command-end","utc":"%s","exit_code":%s}\n' "$(date -u +'%Y-%m-%dT%H:%M:%SZ')" "$result" >> "$output"
exit "$result"
