#!/usr/bin/env bash
# Run after cargo build -p desktop --release --features macos-smoke --locked.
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
import CoreGraphics

func waitUntil(_ condition: () -> Bool) -> Bool {
    let deadline = ProcessInfo.processInfo.systemUptime + 30
    while !condition() {
        guard ProcessInfo.processInfo.systemUptime < deadline else { return false }
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.1))
    }
    return true
}

func hasWindow(_ app: NSRunningApplication) -> Bool? {
    guard let windows = CGWindowListCopyWindowInfo(
        [.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID
    ) as? [[String: Any]] else { return nil }
    return windows.contains { window in
        (window[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == app.processIdentifier &&
        (window[kCGWindowLayer as String] as? NSNumber)?.intValue == 0
    }
}

func fail(_ reason: String, _ app: NSRunningApplication? = nil) -> Never {
    print("Soulbeet smoke failed: \(reason)")
    if let app = app {
        print("pid=\(app.processIdentifier) policy=\(app.activationPolicy.rawValue) " +
              "launched=\(app.isFinishedLaunching) terminated=\(app.isTerminated) " +
              "active=\(app.isActive) hidden=\(app.isHidden) window=\(String(describing: hasWindow(app)))")
        if !app.isTerminated && app.terminate() {
            _ = waitUntil { app.isTerminated }
        }
    }
    exit(1)
}

_ = NSApplication.shared
let url = URL(fileURLWithPath: CommandLine.arguments[1])
let config = NSWorkspace.OpenConfiguration()
config.createsNewApplicationInstance = true
let hideRequest = url.deletingLastPathComponent().appendingPathComponent("request-hide")
config.environment = ["SOULBEET_MACOS_SMOKE_HIDE": hideRequest.path]
var launched: NSRunningApplication?
NSWorkspace.shared.openApplication(at: url, configuration: config) { app, error in
    DispatchQueue.main.async {
        guard let app = app else { fail("Launch failed: \(String(describing: error))") }
        launched = app
    }
}
guard waitUntil({ launched != nil }), let app = launched else { fail("Launch timed out") }
guard app.bundleURL?.resolvingSymlinksInPath().path == url.resolvingSymlinksInPath().path else {
    fail("Launch Services opened a different bundle")
}

// Dioxus keeps the window off screen until WebKit has initialized the app.
guard waitUntil({
    app.isTerminated || (app.isFinishedLaunching && app.activationPolicy == .regular &&
                         !app.isHidden && hasWindow(app) == true)
}), !app.isTerminated else { fail("No visible application window", app) }
// AppKit can refuse another process's hide() even for a visible, active app.
// Ask this test instance to perform the native Hide action itself.
do {
    try Data().write(to: hideRequest, options: .atomic)
} catch {
    fail("Could not request Hide: \(error)", app)
}
guard waitUntil({
    app.isTerminated || (app.isHidden && hasWindow(app) == false)
}), !app.isTerminated else { fail("Hide did not hide the running app", app) }
guard app.terminate() else { fail("AppKit refused Quit", app) }
guard waitUntil({ app.isTerminated }) else { fail("Quit timed out", app) }
print("Soulbeet launched, displayed its window, hid, and quit.")
SWIFT
