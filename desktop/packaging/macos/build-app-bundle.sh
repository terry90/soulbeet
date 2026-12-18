#!/usr/bin/env bash
# Builds Soulbeet.app from a release build of the desktop crate.
# Needs: macOS (sips, iconutil, codesign), python3, and release desktop binary already built.
#
# Environment variables:
#   OUTPUT_PATH   Destination .app path (default: <target>/Soulbeet.app)
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "Error: build-app-bundle.sh must run on macOS (requires sips, iconutil, and codesign)." >&2
  exit 1
fi

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
APP="${OUTPUT_PATH:-$TARGET_DIR/Soulbeet.app}"
BIN="$TARGET_DIR/release/desktop"

# The bundle path is deleted and rebuilt below, so never accept a plain directory.
if [[ "$APP" != *.app ]]; then
  echo "Error: OUTPUT_PATH must end in .app (got $APP)" >&2
  exit 1
fi

if [[ ! -x "$BIN" ]]; then
  echo "Error: release desktop binary not found at $BIN" >&2
  echo "Build it first with: MACOSX_DEPLOYMENT_TARGET=12.0 LIBRARY_PATH=\"\$(brew --prefix)/lib\" cargo build -p desktop --release --locked" >&2
  exit 1
fi

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/desktop/Cargo.toml" | head -1)"
if [[ -z "$VERSION" ]]; then
  echo "Error: could not extract package version from $ROOT/desktop/Cargo.toml" >&2
  exit 1
fi

# Apple CFBundleVersion must be 1 to 3 dot-separated integers (strip pre-release/build metadata).
BUNDLE_VERSION="${VERSION%%[-+]*}"
if [[ ! "$BUNDLE_VERSION" =~ ^[0-9]+(\.[0-9]+){0,2}$ ]]; then
  echo "Error: derived CFBundleVersion '$BUNDLE_VERSION' from '$VERSION' is not a valid Apple numeric version" >&2
  exit 1
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/Soulbeet"

# App icon: the pixel-art logo in a macOS rounded square, at every iconset size.
python3 -I "$ROOT/desktop/packaging/macos/make-icon-png.py" \
  "$ROOT/ui/assets/logo.svg" "$WORK/icon-1024.png"
ICONSET="$WORK/AppIcon.iconset"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$WORK/icon-1024.png" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "$double" "$double" "$WORK/icon-1024.png" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Soulbeet</string>
  <key>CFBundleDisplayName</key><string>Soulbeet</string>
  <key>CFBundleIdentifier</key><string>org.soulbeet.Soulbeet</string>
  <key>CFBundleExecutable</key><string>Soulbeet</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${BUNDLE_VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.music</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>Soulbeet connects to your personal music server on your local network to play and sync your library.</string>
  <key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
</dict>
</plist>
PLIST

# Sign the whole bundle ad hoc (no Apple account needed). A binary signed on its own and
# copied into the bundle does not match it, and macOS 26 then shows no menu bar status item.
codesign --force --deep --sign - "$APP"

echo "Built $APP ($VERSION, build $BUNDLE_VERSION)"
