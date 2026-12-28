#!/bin/bash
# Builds Soulbeet's core for iPhone and the simulator, and generates its Swift interface.
# Output: SoulbeetCore/client_coreFFI.xcframework and SoulbeetCore/Sources/SoulbeetCore/Generated.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SOULBEET="$(cd "$ROOT/.." && pwd)"
PACKAGE="$ROOT/SoulbeetCore"
OUT="$ROOT/build/core"
RUST="1.91"
DEVICE="aarch64-apple-ios"
SIMULATOR="aarch64-apple-ios-sim"

stop() {
    echo "build-core: $1" >&2
    exit 1
}

if command -v brew >/dev/null; then
    PATH="$(brew --prefix)/opt/rustup/bin:$PATH"
fi

[ -f "$SOULBEET/lib/client-core/Cargo.toml" ] || stop "Missing lib/client-core in $SOULBEET."
command -v rustup >/dev/null || stop "Rust is missing. Run: brew install rustup"
installed="$(rustup target list --toolchain "$RUST" --installed 2>/dev/null)" ||
    stop "Rust $RUST is missing. Run: rustup toolchain install $RUST --profile minimal"
for target in "$DEVICE" "$SIMULATOR"; do
    grep -qx "$target" <<<"$installed" ||
        stop "A Rust target is missing. Run: rustup target add --toolchain $RUST $target"
done
xcrun --sdk iphoneos --show-sdk-path >/dev/null 2>&1 ||
    stop "The iOS SDK is missing. Install Xcode, then run: sudo xcode-select -s /Applications/Xcode.app"

export CARGO_TARGET_DIR="$ROOT/build/rust"
export RUSTUP_TOOLCHAIN="$RUST" # also for the cargo that uniffi-bindgen starts
# When Rust 1.91 strips a library, its string table can end up at an offset that is not a multiple
# of 8, and macOS 27 refuses to load it ("mis-aligned LINKEDIT string pool"). This hits sqlx-macros,
# which has to run on this Mac during every build.
export CARGO_PROFILE_DEV_STRIP=none CARGO_PROFILE_RELEASE_STRIP=none

# uniffi-bindgen calls cargo metadata, so everything runs from inside Soulbeet's folder.
cd "$SOULBEET"

for target in "$DEVICE" "$SIMULATOR"; do
    echo "== Core for $target"
    IPHONEOS_DEPLOYMENT_TARGET=18.0 cargo rustc --locked --release \
        -p client-core --lib --crate-type staticlib --target "$target"
done

echo "== Swift interface"
CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked \
    -p client-core --features bindgen-cli --lib --bin uniffi-bindgen
rm -rf "$OUT"
mkdir -p "$OUT/swift" "$OUT/headers"
"$CARGO_TARGET_DIR/debug/uniffi-bindgen" generate \
    --library "$CARGO_TARGET_DIR/debug/libclient_core.dylib" --language swift --out-dir "$OUT/swift"
cp "$OUT/swift/client_coreFFI.h" "$OUT/headers/"
cp "$OUT/swift/client_coreFFI.modulemap" "$OUT/headers/module.modulemap"

echo "== Package"
xcodebuild -create-xcframework \
    -library "$CARGO_TARGET_DIR/$DEVICE/release/libclient_core.a" -headers "$OUT/headers" \
    -library "$CARGO_TARGET_DIR/$SIMULATOR/release/libclient_core.a" -headers "$OUT/headers" \
    -output "$OUT/client_coreFFI.xcframework"
mkdir -p "$PACKAGE/Sources/SoulbeetCore/Generated"
cp "$OUT/swift/client_core.swift" "$PACKAGE/Sources/SoulbeetCore/Generated/"
rm -rf "$PACKAGE/client_coreFFI.xcframework"
mv "$OUT/client_coreFFI.xcframework" "$PACKAGE/"

# Apple uses a numeric version even for TestFlight builds of prerelease tags.
version="$(sed -nE 's/^version = "([0-9]+\.[0-9]+\.[0-9]+)(-[^"]+)?"/\1/p' lib/client-core/Cargo.toml)"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || stop "Cannot read the client-core version."
printf 'MARKETING_VERSION = %s\n' "$version" > "$ROOT/build/Version.xcconfig"
echo "Done: $PACKAGE"
