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
OUTPUT="${OUTPUT_PATH:-$TARGET_DIR/Soulbeet.app}"
BIN="$TARGET_DIR/release/desktop"
BUNDLE_ID=org.soulbeet.Soulbeet

if [[ "$OUTPUT" != /* ]]; then
  OUTPUT="$PWD/$OUTPUT"
fi
if [[ "${OUTPUT##*/}" != ?*.app ]]; then
  echo "Error: OUTPUT_PATH must name a .app bundle (got $OUTPUT)" >&2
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

# Keep prerelease/build metadata in SoulbeetVersion, outside Apple's numeric version fields.
BUNDLE_VERSION="${VERSION%%[-+]*}"
if [[ ! "$BUNDLE_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Error: invalid bundle version '$BUNDLE_VERSION' from '$VERSION'" >&2
  exit 1
fi

# Keep staging and output on the same filesystem for atomic replacement.
mkdir -p "$(dirname "$OUTPUT")"
WORK="$(mktemp -d "$(dirname "$OUTPUT")/.soulbeet.XXXXXXXX")"
trap 'rm -rf "$WORK"' EXIT

APP="$WORK/Soulbeet.app"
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
  <key>CFBundleIdentifier</key><string>${BUNDLE_ID}</string>
  <key>CFBundleExecutable</key><string>Soulbeet</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${BUNDLE_VERSION}</string>
  <key>CFBundleVersion</key><string>${BUNDLE_VERSION}</string>
  <key>SoulbeetVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.music</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>Soulbeet connects to your personal music server on your local network to play and sync your library.</string>
  <key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
</dict>
</plist>
PLIST

plutil -lint "$APP/Contents/Info.plist"
codesign --force --deep --sign - "$APP"
codesign --verify --deep --strict "$APP"

# Darwin renamex_np swaps directories atomically or refuses a competing first install.
python3 -I - "$APP" "$OUTPUT" "$BUNDLE_ID" <<'PY'
import ctypes
import os
import plistlib
from pathlib import Path
import sys

source, dest = map(Path, sys.argv[1:3])
RENAME_SWAP, RENAME_EXCL = 0x02, 0x04
mode = RENAME_EXCL
if os.path.lexists(dest):
    info = dest / "Contents" / "Info.plist"
    if any(p.is_symlink() for p in (dest, info.parent, info)) or not info.is_file():
        sys.exit(f"Refusing to replace unrecognized bundle or symlink: {dest}")
    with info.open("rb") as f:
        if plistlib.load(f).get("CFBundleIdentifier") != sys.argv[3]:
            sys.exit(f"Refusing to replace another application: {dest}")
    mode = RENAME_SWAP

rename = ctypes.CDLL(None, use_errno=True).renamex_np
rename.argtypes = (ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint)
rename.restype = ctypes.c_int
if rename(os.fsencode(source), os.fsencode(dest), mode) != 0:
    sys.exit(f"Could not install {dest}: {os.strerror(ctypes.get_errno())}")
PY

echo "Built $OUTPUT ($VERSION, build $BUNDLE_VERSION)"
