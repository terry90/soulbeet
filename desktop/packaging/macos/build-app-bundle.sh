#!/usr/bin/env bash
# Builds Soulbeet.app from a release build of the desktop crate.
# Usage: desktop/packaging/macos/build-app-bundle.sh [OUTPUT_DIR]   (default: dist)
# Needs: macOS (sips, iconutil), python3, and target/release/desktop already built.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
OUT="${1:-$ROOT/dist}"
APP="$OUT/Soulbeet.app"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/desktop/Cargo.toml" | head -1)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$ROOT/target/release/desktop" "$APP/Contents/MacOS/Soulbeet"

# App icon: the pixel-art logo in a macOS rounded square, at every iconset size.
python3 -I "$ROOT/desktop/packaging/macos/make-icon-png.py" \
  "$ROOT/desktop/packaging/org.soulbeet.Desktop.svg" "$WORK/icon-1024.png"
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
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.music</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

# Sign the whole bundle ad hoc (no Apple account needed). A binary signed on its own and
# copied into the bundle does not match it, and macOS 26 then shows no menu bar status item.
codesign --force --deep --sign - "$APP"

echo "Built $APP ($VERSION)"
