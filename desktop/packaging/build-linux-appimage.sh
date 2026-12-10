#!/usr/bin/env bash
set -euo pipefail

# Builds a self-contained Linux AppImage of Soulbeet Desktop.
#
# What is bundled inside the AppImage:
#   - usr/bin/soulbeet-desktop (with RPATH=$ORIGIN/../lib)
#   - usr/lib/libmpv.so.2 (lean audio-only libmpv with static audio FFmpeg + HTTPS/TLS)
#   - usr/lib/libxdo.so.3 (required by dioxus-desktop/muda on Linux)
#   - Desktop entry and scalable SVG icon
#
# Host runtime expectations (standard Linux desktop libraries not bundled into AppImages):
#   - glibc >= 2.35 (when built on Ubuntu 22.04 in CI), OpenSSL 3, D-Bus, PulseAudio/ALSA
#   - GTK 3 + WebKitGTK 4.1 (for distros without host WebKitGTK 4.1, use the Flatpak bundle)
#
# Environment variables:
#   OUTPUT_PATH   Destination .AppImage path (default: <target>/Soulbeet-<arch>.AppImage)
#   MPV_PREFIX    Pre-built audio-only libmpv prefix (built automatically if absent)
#   MAX_GLIBC     Optional max allowed GLIBC symbol version (e.g. 2.35 in CI)

CALLER_PWD="$PWD"
if [[ -n "${OUTPUT_PATH:-}" && "${OUTPUT_PATH}" != /* ]]; then
    OUTPUT_PATH="${CALLER_PWD}/${OUTPUT_PATH}"
fi

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"
MPV_PREFIX="${MPV_PREFIX:-$TARGET_DIR/audio-mpv-prefix}"

export ARCH="${ARCH:-x86_64}"
export APPIMAGE_EXTRACT_AND_RUN="${APPIMAGE_EXTRACT_AND_RUN:-1}"

if [[ ! -s "$REPO_ROOT/web/assets/tailwind.css" ]]; then
    echo "ERROR: missing compiled stylesheet at web/assets/tailwind.css (embedded by desktop/src/assets.rs)." >&2
    exit 1
fi

echo "==> Checking required host build libraries via pkg-config..."
for pkg in webkit2gtk-4.1 gtk+-3.0 dbus-1 openssl; do
    if ! pkg-config --exists "$pkg"; then
        echo "ERROR: missing development package '$pkg' (install via dnf/apt/pacman)." >&2
        exit 1
    fi
    echo "    $pkg $(pkg-config --modversion "$pkg")"
done

LDCONFIG_BIN="$(command -v ldconfig || echo /sbin/ldconfig)"
LDCONFIG_CACHE="$("$LDCONFIG_BIN" -p 2>/dev/null || true)"
if ! pkg-config --exists libxdo 2>/dev/null \
    && ! compgen -G '/usr/lib*/libxdo.so' >/dev/null \
    && ! compgen -G '/usr/lib/*-linux-gnu/libxdo.so' >/dev/null \
    && ! grep -q 'libxdo\.so\.3' <<<"$LDCONFIG_CACHE"; then
    echo "ERROR: missing libxdo development package (install libxdo-dev / libxdo-devel)." >&2
    exit 1
fi

if [[ "$MPV_PREFIX" =~ [[:space:]] ]]; then
    echo "ERROR: MPV_PREFIX cannot contain whitespace: '$MPV_PREFIX'" >&2
    exit 1
fi

echo "==> Ensuring self-contained audio-only libmpv.so.2..."
MPV_PREFIX="$MPV_PREFIX" "$REPO_ROOT/desktop/packaging/build-audio-libmpv.sh"

MPV_SO_SRC="$(readlink -f "$MPV_PREFIX/lib/libmpv.so.2")"
if [[ ! -f "$MPV_SO_SRC" ]]; then
    echo "ERROR: built libmpv.so.2 not found under $MPV_PREFIX/lib" >&2
    exit 1
fi

echo "==> Building Soulbeet Desktop release binary against bundled audio-only libmpv..."
export PKG_CONFIG_PATH="$MPV_PREFIX/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
export LIBRARY_PATH="$MPV_PREFIX/lib${LIBRARY_PATH:+:$LIBRARY_PATH}"
export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-L native=$MPV_PREFIX/lib -C link-arg=-Wl,--disable-new-dtags -C link-arg=-Wl,-rpath,\$ORIGIN/../lib"

cargo build --release --locked -p desktop
BIN_SRC="$TARGET_DIR/release/desktop"

if [[ ! -f "$BIN_SRC" ]]; then
    echo "ERROR: could not locate compiled desktop binary at $BIN_SRC." >&2
    exit 1
fi

# Resolve the exact libxdo.so.3 that the compiled binary links against
XDO_SO_SRC="$(ldd "$BIN_SRC" | awk '/libxdo\.so\.3/ && !found { print $3; found=1 }')"
if [[ -z "${XDO_SO_SRC:-}" || ! -f "$XDO_SO_SRC" ]]; then
    echo "ERROR: could not locate libxdo.so.3 linked by $BIN_SRC." >&2
    exit 1
fi
XDO_SO_SRC="$(readlink -f "$XDO_SO_SRC")"

APPDIR="$TARGET_DIR/AppDir"
rm -rf "$APPDIR"
mkdir -p \
    "$APPDIR/usr/bin" \
    "$APPDIR/usr/lib" \
    "$APPDIR/usr/share/applications" \
    "$APPDIR/usr/share/metainfo" \
    "$APPDIR/usr/share/icons/hicolor/scalable/apps"

install -m 0755 "$BIN_SRC" "$APPDIR/usr/bin/soulbeet-desktop"
install -m 0755 "$MPV_SO_SRC" "$APPDIR/usr/lib/libmpv.so.2"
install -m 0755 "$XDO_SO_SRC" "$APPDIR/usr/lib/libxdo.so.3"

if command -v patchelf >/dev/null 2>&1; then
    patchelf --force-rpath --set-rpath '$ORIGIN/../lib' "$APPDIR/usr/bin/soulbeet-desktop"
    patchelf --force-rpath --set-rpath '$ORIGIN' "$APPDIR/usr/lib/libmpv.so.2"
    patchelf --force-rpath --set-rpath '$ORIGIN' "$APPDIR/usr/lib/libxdo.so.3"
fi

install -m 0644 "$REPO_ROOT/desktop/packaging/org.soulbeet.Desktop.desktop" \
    "$APPDIR/usr/share/applications/org.soulbeet.Desktop.desktop"
cp "$REPO_ROOT/desktop/packaging/org.soulbeet.Desktop.desktop" "$APPDIR/org.soulbeet.Desktop.desktop"
install -m 0644 "$REPO_ROOT/desktop/packaging/flatpak/org.soulbeet.Desktop.metainfo.xml" \
    "$APPDIR/usr/share/metainfo/org.soulbeet.Desktop.appdata.xml"
install -m 0644 "$REPO_ROOT/desktop/packaging/org.soulbeet.Desktop.svg" \
    "$APPDIR/usr/share/icons/hicolor/scalable/apps/org.soulbeet.Desktop.svg"
cp "$REPO_ROOT/desktop/packaging/org.soulbeet.Desktop.svg" "$APPDIR/org.soulbeet.Desktop.svg"
cp "$REPO_ROOT/desktop/packaging/org.soulbeet.Desktop.svg" "$APPDIR/.DirIcon"

# Keep AppRun clean: RPATH=$ORIGIN/../lib resolves bundled libs solely for
# soulbeet-desktop without leaking LD_LIBRARY_PATH into child processes (xdg-open, WebKit).
cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "${0}")")"
exec "$HERE/usr/bin/soulbeet-desktop" "$@"
EOF
chmod +x "$APPDIR/AppRun"

# ---------------------------------------------------------------------------
# Strict post-build ELF & runtime resolution verification gate
# ---------------------------------------------------------------------------
echo "==> Verifying AppDir ELF linkage and bundled library resolution..."
APP_BIN="$APPDIR/usr/bin/soulbeet-desktop"
APP_LIB_DIR="$(cd "$APPDIR/usr/lib" && pwd)"

APP_DYN="$(readelf -d "$APP_BIN")"
if ! grep -Eq '\(RPATH\).*\$ORIGIN/\.\./lib' <<<"$APP_DYN"; then
    echo "ERROR: $APP_BIN is missing DT_RPATH=\$ORIGIN/../lib." >&2
    echo "$APP_DYN" >&2
    exit 1
fi

LDD_OUT="$(env -u LD_LIBRARY_PATH ldd "$APP_BIN")"
if grep -q 'not found' <<<"$LDD_OUT"; then
    echo "ERROR: unresolved shared libraries in $APP_BIN:" >&2
    grep 'not found' <<<"$LDD_OUT" >&2
    exit 1
fi

RESOLVED_MPV="$(echo "$LDD_OUT" | awk '/libmpv\.so\.2/ && !found { print $3; found=1 }')"
RESOLVED_XDO="$(echo "$LDD_OUT" | awk '/libxdo\.so\.3/ && !found { print $3; found=1 }')"

if [[ "$(readlink -f "${RESOLVED_MPV:-/nonexistent}")" != "$(readlink -f "$APP_LIB_DIR/libmpv.so.2")" ]]; then
    echo "ERROR: libmpv.so.2 resolved to '${RESOLVED_MPV:-<none>}' instead of bundled '$APP_LIB_DIR/libmpv.so.2'." >&2
    exit 1
fi

if [[ "$(readlink -f "${RESOLVED_XDO:-/nonexistent}")" != "$(readlink -f "$APP_LIB_DIR/libxdo.so.3")" ]]; then
    echo "ERROR: libxdo.so.3 resolved to '${RESOLVED_XDO:-<none>}' instead of bundled '$APP_LIB_DIR/libxdo.so.3'." >&2
    exit 1
fi

echo "    libmpv.so.2 -> $RESOLVED_MPV ($(du -h "$APP_LIB_DIR/libmpv.so.2" | cut -f1))"
echo "    libxdo.so.3 -> $RESOLVED_XDO ($(du -h "$APP_LIB_DIR/libxdo.so.3" | cut -f1))"

BIN_ALLOWED_REGEX='^(libmpv\.so\.2|libxdo\.so\.3|libdbus-1\.so\.3|libwebkit2gtk-4\.1\.so\.0|libjavascriptcoregtk-4\.1\.so\.0|libsoup-3\.0\.so\.0|libgtk-3\.so\.0|libgdk-3\.so\.0|libgdk_pixbuf-2\.0\.so\.0|libcairo\.so\.2|libpango-1\.0\.so\.0|libpangocairo-1\.0\.so\.0|libatk-1\.0\.so\.0|libgio-2\.0\.so\.0|libgobject-2\.0\.so\.0|libglib-2\.0\.so\.0|libssl\.so\.3|libcrypto\.so\.3|libgcc_s\.so\.1|libm\.so\.6|libc\.so\.6|libdl\.so\.2|libpthread\.so\.0|librt\.so\.1|ld-linux-x86-64\.so\.2|ld-linux-aarch64\.so\.1)$'
BIN_NEEDED="$(readelf -d "$APP_BIN" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p')"
BIN_UNEXPECTED="$(echo "$BIN_NEEDED" | grep -Ev "$BIN_ALLOWED_REGEX" || true)"
if [[ -n "$BIN_UNEXPECTED" ]]; then
    echo "ERROR: soulbeet-desktop links non-allowlisted DT_NEEDED libraries:" >&2
    echo "$BIN_UNEXPECTED" >&2
    exit 1
fi

XDO_ALLOWED_REGEX='^(libX11\.so\.6|libXtst\.so\.6|libXinerama\.so\.1|libxkbcommon\.so\.0|libgcc_s\.so\.1|libc\.so\.6|libm\.so\.6|ld-linux-x86-64\.so\.2|ld-linux-aarch64\.so\.1)$'
XDO_NEEDED="$(readelf -d "$APP_LIB_DIR/libxdo.so.3" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p')"
XDO_UNEXPECTED="$(echo "$XDO_NEEDED" | grep -Ev "$XDO_ALLOWED_REGEX" || true)"
if [[ -n "$XDO_UNEXPECTED" ]]; then
    echo "ERROR: bundled libxdo.so.3 links non-allowlisted DT_NEEDED libraries:" >&2
    echo "$XDO_UNEXPECTED" >&2
    exit 1
fi

MPV_ALLOWED_REGEX='^(libc\.so\.6|libm\.so\.6|libdl\.so\.2|libpthread\.so\.0|librt\.so\.1|libgcc_s\.so\.1|libstdc\+\+\.so\.6|ld-linux-x86-64\.so\.2|ld-linux-aarch64\.so\.1|libz\.so\.1|libssl\.so\.3|libcrypto\.so\.3|libpulse\.so\.0|libasound\.so\.2|libfreetype\.so\.6|libfribidi\.so\.0|libharfbuzz\.so\.0)$'
MPV_NEEDED="$(readelf -d "$APP_LIB_DIR/libmpv.so.2" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p')"
MPV_UNEXPECTED="$(echo "$MPV_NEEDED" | grep -Ev "$MPV_ALLOWED_REGEX" || true)"
if [[ -n "$MPV_UNEXPECTED" ]]; then
    echo "ERROR: bundled libmpv.so.2 links non-allowlisted DT_NEEDED libraries:" >&2
    echo "$MPV_UNEXPECTED" >&2
    exit 1
fi

if [[ -n "${MAX_GLIBC:-}" ]]; then
    echo "==> Verifying max GLIBC symbol version <= ${MAX_GLIBC}..."
    for elf in "$APP_BIN" "$APP_LIB_DIR/libmpv.so.2" "$APP_LIB_DIR/libxdo.so.3"; do
        MAX_FOUND="$(readelf --version-info "$elf" | grep -oE 'GLIBC_[0-9]+\.[0-9]+(\.[0-9]+)?' | sed 's/^GLIBC_//' | sort -V | tail -n 1 || true)"
        echo "    $(basename "$elf"): max GLIBC_${MAX_FOUND:-none}"
        if [[ -n "$MAX_FOUND" && "$(printf '%s\n%s\n' "$MAX_GLIBC" "$MAX_FOUND" | sort -V | tail -n 1)" != "$MAX_GLIBC" ]]; then
            echo "ERROR: $elf requires GLIBC_${MAX_FOUND}, exceeding MAX_GLIBC=${MAX_GLIBC}." >&2
            exit 1
        fi
    done
fi

if command -v appimagetool >/dev/null 2>&1; then
    OUT="${OUTPUT_PATH:-$TARGET_DIR/Soulbeet-${ARCH}.AppImage}"
    mkdir -p "$(dirname "$OUT")"
    ARCH="$ARCH" APPIMAGE_EXTRACT_AND_RUN="$APPIMAGE_EXTRACT_AND_RUN" appimagetool "$APPDIR" "$OUT"
    echo "==> Created self-contained AppImage: $OUT ($(du -h "$OUT" | cut -f1))"
else
    echo "==> Prepared AppDir at: $APPDIR (install appimagetool to pack into .AppImage)"
fi
