#!/usr/bin/env bash
set -euo pipefail

# Builds a self-contained single-file Flatpak bundle (.flatpak) for Soulbeet Desktop.
#
# Uses org.gnome.Platform//50 (providing GTK 3, WebKitGTK 4.1, OpenSSL 3, PulseAudio/ALSA,
# and host Wayland/Mesa integration) and bundles audio-only libmpv.so.2 + libxdo.so.3 inside /app/lib.
#
# Prerequisites:
#   - flatpak, flatpak-builder, cargo (for offline `cargo vendor`)
#   - Flathub runtimes installed (script installs them automatically into --user if missing):
#     org.gnome.Platform//50, org.gnome.Sdk//50, org.freedesktop.Sdk.Extension.rust-stable//25.08
#
# Environment variables:
#   OUTPUT_PATH   Destination .flatpak path (default: <target>/Soulbeet-<arch>.flatpak)
#   FLATPAK_STATE Persistent flatpak-builder state dir (default: <target>/flatpak-state)

CALLER_PWD="$PWD"
if [[ -n "${OUTPUT_PATH:-}" && "${OUTPUT_PATH}" != /* ]]; then
    OUTPUT_PATH="${CALLER_PWD}/${OUTPUT_PATH}"
fi

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"
ARCH="${ARCH:-x86_64}"
OUT="${OUTPUT_PATH:-$TARGET_DIR/Soulbeet-${ARCH}.flatpak}"
FLATPAK_WORK="$TARGET_DIR/flatpak-work"
FLATPAK_BUILD="$FLATPAK_WORK/build-dir"
FLATPAK_REPO="$FLATPAK_WORK/repo"
FLATPAK_STATE="${FLATPAK_STATE:-$TARGET_DIR/flatpak-state}"
STAGE_SRC="$FLATPAK_WORK/src"

if [[ ! -s "$REPO_ROOT/web/assets/tailwind.css" ]]; then
    echo "ERROR: missing compiled stylesheet at web/assets/tailwind.css (embedded by desktop/src/assets.rs)." >&2
    exit 1
fi

for tool in flatpak flatpak-builder cargo readelf; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "ERROR: required tool '$tool' not found on PATH." >&2
        exit 1
    fi
done

if command -v appstreamcli >/dev/null 2>&1; then
    echo "==> Validating AppStream metainfo..."
    appstreamcli validate --no-net "$REPO_ROOT/desktop/packaging/flatpak/org.soulbeet.Desktop.metainfo.xml"
fi

echo "==> Ensuring Flathub remote and GNOME 50 + Rust SDK runtimes..."
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user -y --noninteractive flathub \
    org.gnome.Platform//50 \
    org.gnome.Sdk//50 \
    org.freedesktop.Sdk.Extension.rust-stable//25.08

echo "==> Staging clean workspace and vendoring Cargo crates for offline Flatpak build..."
rm -rf "$STAGE_SRC" "$FLATPAK_BUILD" "$FLATPAK_REPO"
mkdir -p "$STAGE_SRC" "$FLATPAK_STATE"

# Copy workspace sources without target/, .git/, android/, e2e/, node_modules/, docs, artifacts, or scratch DBs
tar -C "$REPO_ROOT" \
    --exclude='./.git' \
    --exclude='./target' \
    --exclude='./android' \
    --exclude='./e2e' \
    --exclude='./docs' \
    --exclude='./node_modules' \
    --exclude='./screenshots' \
    --exclude='./dist' \
    --exclude='./dist-play' \
    --exclude='./.env*' \
    --exclude='./*.AppImage' \
    --exclude='./*.flatpak' \
    --exclude='./*.apk' \
    --exclude='./soulbeet.db*' \
    -cf - . | tar -C "$STAGE_SRC" -xf -

mkdir -p "$STAGE_SRC/.cargo"
(
    cd "$STAGE_SRC"
    cargo vendor --locked vendor > .cargo/config.toml
)

cp "$REPO_ROOT/desktop/packaging/flatpak/org.soulbeet.Desktop.yml" "$FLATPAK_WORK/org.soulbeet.Desktop.yml"

echo "==> Building Flatpak with flatpak-builder..."
flatpak-builder \
    --force-clean \
    --user \
    --disable-rofiles-fuse \
    --state-dir="$FLATPAK_STATE" \
    --repo="$FLATPAK_REPO" \
    "$FLATPAK_BUILD" \
    "$FLATPAK_WORK/org.soulbeet.Desktop.yml"

echo "==> Verifying Flatpak ELF linkage inside built app tree..."
FP_BIN="$FLATPAK_BUILD/files/bin/soulbeet-desktop"
FP_MPV="$(readlink -f "$FLATPAK_BUILD/files/lib/libmpv.so.2")"
FP_XDO="$(readlink -f "$FLATPAK_BUILD/files/lib/libxdo.so.3")"

for f in "$FP_BIN" "$FP_MPV" "$FP_XDO"; do
    if [[ ! -f "$f" ]]; then
        echo "ERROR: expected Flatpak artifact missing: $f" >&2
        exit 1
    fi
done

MPV_ALLOWED_REGEX='^(libc\.so\.6|libm\.so\.6|libdl\.so\.2|libpthread\.so\.0|librt\.so\.1|libgcc_s\.so\.1|libstdc\+\+\.so\.6|ld-linux-x86-64\.so\.2|ld-linux-aarch64\.so\.1|libz\.so\.1|libssl\.so\.3|libcrypto\.so\.3|libpulse\.so\.0|libasound\.so\.2|libfreetype\.so\.6|libfribidi\.so\.0|libharfbuzz\.so\.0)$'
FP_MPV_UNEXPECTED="$(readelf -d "$FP_MPV" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p' | grep -Ev "$MPV_ALLOWED_REGEX" || true)"
if [[ -n "$FP_MPV_UNEXPECTED" ]]; then
    echo "ERROR: Flatpak libmpv.so.2 links non-allowlisted libraries:" >&2
    echo "$FP_MPV_UNEXPECTED" >&2
    exit 1
fi

XDO_ALLOWED_REGEX='^(libX11\.so\.6|libXi\.so\.6|libXtst\.so\.6|libXinerama\.so\.1|libxkbcommon\.so\.0|libgcc_s\.so\.1|libc\.so\.6|libm\.so\.6|ld-linux-x86-64\.so\.2|ld-linux-aarch64\.so\.1)$'
FP_XDO_UNEXPECTED="$(readelf -d "$FP_XDO" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p' | grep -Ev "$XDO_ALLOWED_REGEX" || true)"
if [[ -n "$FP_XDO_UNEXPECTED" ]]; then
    echo "ERROR: Flatpak libxdo.so.3 links non-allowlisted libraries:" >&2
    echo "$FP_XDO_UNEXPECTED" >&2
    exit 1
fi

BIN_ALLOWED_REGEX='^(libmpv\.so\.2|libxdo\.so\.3|libdbus-1\.so\.3|libwebkit2gtk-4\.1\.so\.0|libjavascriptcoregtk-4\.1\.so\.0|libsoup-3\.0\.so\.0|libgtk-3\.so\.0|libgdk-3\.so\.0|libgdk_pixbuf-2\.0\.so\.0|libcairo\.so\.2|libpango-1\.0\.so\.0|libpangocairo-1\.0\.so\.0|libatk-1\.0\.so\.0|libgio-2\.0\.so\.0|libgobject-2\.0\.so\.0|libglib-2\.0\.so\.0|libssl\.so\.3|libcrypto\.so\.3|libgcc_s\.so\.1|libm\.so\.6|libc\.so\.6|libdl\.so\.2|libpthread\.so\.0|librt\.so\.1|ld-linux-x86-64\.so\.2|ld-linux-aarch64\.so\.1)$'
FP_BIN_UNEXPECTED="$(readelf -d "$FP_BIN" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p' | grep -Ev "$BIN_ALLOWED_REGEX" || true)"
if [[ -n "$FP_BIN_UNEXPECTED" ]]; then
    echo "ERROR: Flatpak soulbeet-desktop links non-allowlisted libraries:" >&2
    echo "$FP_BIN_UNEXPECTED" >&2
    exit 1
fi

echo "==> Exporting single-file Flatpak bundle..."
mkdir -p "$(dirname "$OUT")"
flatpak build-bundle \
    --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
    "$FLATPAK_REPO" \
    "$OUT" \
    org.soulbeet.Desktop

echo "==> Created Flatpak bundle: $OUT ($(du -h "$OUT" | cut -f1))"
