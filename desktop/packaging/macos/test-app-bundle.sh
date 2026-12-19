#!/usr/bin/env bash
# Runs on macOS with a release desktop executable.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
BUILD="$ROOT/desktop/packaging/macos/build-app-bundle.sh"
WORK="$(mktemp -d "${CARGO_TARGET_DIR:-$ROOT/target}/bundle-test.XXXXXXXX")"
trap 'rm -rf "$WORK"' EXIT
APP="$WORK/Soulbeet.app"
INFO="$APP/Contents/Info.plist"

OUTPUT_PATH="$APP" "$BUILD"
plutil -lint "$INFO"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/desktop/Cargo.toml" | head -1)"
[[ "$(plutil -extract SoulbeetVersion raw -o - "$INFO")" == "$VERSION" ]]
[[ "$(plutil -extract CFBundleIdentifier raw -o - "$INFO")" == org.soulbeet.Soulbeet ]]
for key in CFBundleVersion CFBundleShortVersionString; do
  value="$(plutil -extract "$key" raw -o - "$INFO")"
  [[ "$value" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && "$value" == "${VERSION%%[-+]*}" ]]
done
[[ -s "$APP/Contents/Resources/AppIcon.icns" ]]
otool -L "$APP/Contents/MacOS/Soulbeet" | grep 'libmpv.*\.dylib'
codesign --verify --deep --strict "$APP"

other="$WORK/Other App.app"
mkdir -p "$other/Contents"
cp "$INFO" "$other/Contents/Info.plist"
plutil -replace CFBundleIdentifier -string org.example.Other "$other/Contents/Info.plist"
ln -s "$APP" "$WORK/Link.app"
for dest in "$other" "$WORK/Link.app"; do
  if OUTPUT_PATH="$dest" "$BUILD"; then
    echo "Unexpectedly replaced $dest" >&2
    exit 1
  fi
done
[[ -L "$WORK/Link.app" ]]
[[ "$(plutil -extract CFBundleIdentifier raw -o - "$other/Contents/Info.plist")" == org.example.Other ]]

# A failed signing step must leave the previous working app in place.
mkdir "$WORK/fail"
printf '#!/bin/sh\nexit 1\n' > "$WORK/fail/codesign"
chmod +x "$WORK/fail/codesign"
if PATH="$WORK/fail:$PATH" OUTPUT_PATH="$APP" "$BUILD"; then
  echo "Accepted a failed signature" >&2
  exit 1
fi
codesign --verify --deep --strict "$APP"
OUTPUT_PATH="$APP" "$BUILD"
codesign --verify --deep --strict "$APP"

# Launch through Launch Services and request native termination of only this instance.
swift - "$APP" <<'SWIFT'
import AppKit

func waitFor(_ condition: () -> Bool) {
    let deadline = Date().addingTimeInterval(30)
    while !condition() {
        guard Date() < deadline else { fatalError("Timed out waiting for Soulbeet") }
        RunLoop.main.run(until: Date().addingTimeInterval(0.1))
    }
}

let url = URL(fileURLWithPath: CommandLine.arguments[1])
let config = NSWorkspace.OpenConfiguration()
config.createsNewApplicationInstance = true
var launched: NSRunningApplication?
NSWorkspace.shared.openApplication(at: url, configuration: config) { app, error in
    guard let app = app else { fatalError("Launch failed: \(String(describing: error))") }
    DispatchQueue.main.async { launched = app }
}
waitFor { launched?.isFinishedLaunching == true }
let app = launched!
guard app.hide() else { fatalError("Could not hide Soulbeet") }
waitFor { app.isHidden }
guard app.terminate() else { fatalError("Native Quit failed") }
waitFor { app.isTerminated }
SWIFT
