#!/bin/bash
# Verify the screen saver bundle and its hosting (HS2-MZM988): bundle structure, the principal class
# loads from the built bundle, and the saver view renders the page, takes snapshots, and resizes.
#   check.sh [--headless] [work-dir] [web-dist-dir]
#   check.sh [--headless] --build-web
set -euo pipefail
headless=false
if [[ "${1:-}" == --headless ]]; then
  headless=true
  shift
fi
root="$(cd "$(dirname "$0")" && pwd)"
if [[ "${1:-}" == --build-web ]]; then
  # HS2-CWP7G0: build once in an isolated directory for the local and Platforms gates.
  work="$(mktemp -d)"
  trap 'rm -rf -- "$work"' EXIT
  web="$work/web"
  npm --prefix "$root/../web" run build:saver -- --outDir "$web"
else
  work="${1:-$(mktemp -d)}"
  web="${2:-$root/../web/dist-saver}"
fi
bundle="$("$root/build.sh" "$work/bundle" "$web" | tail -1)"

test -x "$bundle/Contents/MacOS/HotSheetSaver"
test -f "$bundle/Contents/Resources/standby/index.html"
plutil -lint "$bundle/Contents/Info.plist" >/dev/null
test "$(plutil -extract NSPrincipalClass raw "$bundle/Contents/Info.plist")" = HotSheetSaverView
test "$(lipo -archs "$bundle/Contents/MacOS/HotSheetSaver" | tr ' ' '\n' | sort | tr '\n' ' ')" = "arm64 x86_64 "
codesign --verify --strict "$bundle"

# Exercise the lifecycle and the coalescing used by the production view without AppKit.
swiftc -swift-version 5 -o "$work/presentation" \
  "$root/Sources/SaverPresentation.swift" "$root/Harness/Presentation/main.swift"
"$work/presentation"

# Compile the real hosting harness even in headless mode.
swiftc -swift-version 5 -o "$work/harness" \
  -framework AppKit -framework WebKit -framework ScreenSaver \
  "$root"/Sources/*.swift "$root/Harness/main.swift"
if "$headless"; then
  echo "OK: signed universal saver bundle and compiled hosting harness"
  exit 0
fi

# The principal class is found by the name the engine reads from Info.plist.
cat > "$work/load.swift" <<'SWIFT'
import AppKit
let bundle = Bundle(path: CommandLine.arguments[1])!
guard bundle.load(), let principal = bundle.principalClass else { print("FAIL: bundle did not load"); exit(1) }
guard NSStringFromClass(principal) == "HotSheetSaverView" else { print("FAIL: principal class \(principal)"); exit(1) }
print("principal:\(NSStringFromClass(principal))")
SWIFT
swiftc -o "$work/load" "$work/load.swift"
"$work/load" "$bundle"

# Host the view with the real page and exercise it. The harness compiles the sources directly so it can
# point the snapshot lookup at a temporary home; the page comes from the built bundle's resources.
mkdir -p "$work/home"
node --experimental-strip-types --no-warnings "$root/../web/scripts/write-standby-saver-fixture.mts" "$work/snapshot.json"
"$work/harness" "$bundle/Contents/Resources/standby" "$work/home" "$work/snapshot.json" ${CAPTURE_PREFIX:+"$CAPTURE_PREFIX"}
