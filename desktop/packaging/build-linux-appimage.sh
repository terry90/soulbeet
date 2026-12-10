#!/usr/bin/env bash
set -euo pipefail

# Builds a fully self-contained Linux AppImage of Soulbeet Desktop.
#
# What is bundled inside the AppImage:
#   - usr/bin/soulbeet-desktop (with DT_RPATH=$ORIGIN/../lib)
#   - usr/lib/libmpv.so.2 (lean audio-only libmpv with static audio FFmpeg + HTTPS/TLS)
#   - usr/lib/libxdo.so.3 (required by dioxus-desktop/muda on Linux)
#   - GTK 3 + WebKitGTK 4.1 + libsoup 3 + GDK-Pixbuf/GIO/GLib schemas + WebKitGTK helper
#     processes (WebKitWebProcess, WebKitNetworkProcess, libwebkit2gtkinjectedbundle.so)
#     deployed via linuxdeploy + linuxdeploy-plugin-gtk, with host display/Mesa/Wayland
#     libraries excluded so the AppImage runs cleanly on Fedora KDE/GNOME, Ubuntu, Debian,
#     and Arch without requiring host libmpv, libxdo, or webkit2gtk-4.1.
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

for tool in cargo readelf patchelf; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "ERROR: required tool '$tool' not found on PATH." >&2
        exit 1
    fi
done

echo "==> Checking required host build libraries via pkg-config..."
for pkg in webkit2gtk-4.1 gtk+-3.0 dbus-1 openssl librsvg-2.0; do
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

LINUXDEPLOY_BIN="${LINUXDEPLOY_BIN:-$(command -v linuxdeploy || command -v linuxdeploy-x86_64.AppImage || true)}"
if [[ -z "${LINUXDEPLOY_BIN:-}" || ! -x "$LINUXDEPLOY_BIN" ]]; then
    echo "ERROR: 'linuxdeploy' not found on PATH (required to bundle WebKitGTK 4.1 + GTK 3)." >&2
    exit 1
fi

GTK_PLUGIN="$REPO_ROOT/desktop/packaging/linuxdeploy-plugin-gtk.sh"
if [[ ! -x "$GTK_PLUGIN" ]]; then
    echo "ERROR: missing executable GTK plugin at $GTK_PLUGIN" >&2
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
install -m 0644 "$REPO_ROOT/desktop/packaging/org.soulbeet.Desktop.desktop" \
    "$APPDIR/usr/share/applications/org.soulbeet.Desktop.desktop"
install -m 0644 "$REPO_ROOT/desktop/packaging/flatpak/org.soulbeet.Desktop.metainfo.xml" \
    "$APPDIR/usr/share/metainfo/org.soulbeet.Desktop.appdata.xml"
install -m 0644 "$REPO_ROOT/desktop/packaging/org.soulbeet.Desktop.svg" \
    "$APPDIR/usr/share/icons/hicolor/scalable/apps/org.soulbeet.Desktop.svg"

# ---------------------------------------------------------------------------
# Stage WebKitGTK 4.1 helper processes & injected bundle (preserving relative
# paths under usr/ so binary-patched libwebkit2gtk-4.1 finds them via ././...)
# ---------------------------------------------------------------------------
echo "==> Staging WebKitGTK 4.1 helper processes and injected bundle..."
WEBKIT_SEARCH_DIRS=(
    "/usr/lib/x86_64-linux-gnu"
    "/usr/lib/aarch64-linux-gnu"
    "/usr/lib64"
    "/usr/lib"
    "/usr/libexec"
)

WEBKIT_HELPER_RELPATHS=(
    "WebKitNetworkProcess"
    "WebKitWebProcess"
    "injected-bundle/libwebkit2gtkinjectedbundle.so"
)

WEBKIT_OPTIONAL_RELPATHS=(
    "WebKitGPUProcess"
)

WEBKIT_STAGED_FILES=()
WEBKIT_DEPLOY_ARGS=()
for rel in "${WEBKIT_HELPER_RELPATHS[@]}"; do
    found_helper=""
    for base in "${WEBKIT_SEARCH_DIRS[@]}"; do
        candidate="${base}/webkit2gtk-4.1/${rel}"
        if [[ -f "$candidate" ]]; then
            found_helper="$candidate"
            break
        fi
    done
    if [[ -z "$found_helper" ]]; then
        echo "ERROR: could not locate WebKitGTK 4.1 helper '${rel}' under standard system paths." >&2
        exit 1
    fi
    dest="$APPDIR/${found_helper#/}"
    mkdir -p "$(dirname "$dest")"
    install -m 0755 "$found_helper" "$dest"
    echo "    staged ${found_helper} -> AppDir/${found_helper#/}"
    WEBKIT_STAGED_FILES+=("$dest")
    WEBKIT_DEPLOY_ARGS+=(--deploy-deps-only "$dest")
done

for rel in "${WEBKIT_OPTIONAL_RELPATHS[@]}"; do
    for base in "${WEBKIT_SEARCH_DIRS[@]}"; do
        candidate="${base}/webkit2gtk-4.1/${rel}"
        if [[ -f "$candidate" ]]; then
            dest="$APPDIR/${candidate#/}"
            mkdir -p "$(dirname "$dest")"
            install -m 0755 "$candidate" "$dest"
            echo "    staged optional ${candidate} -> AppDir/${candidate#/}"
            WEBKIT_STAGED_FILES+=("$dest")
            WEBKIT_DEPLOY_ARGS+=(--deploy-deps-only "$dest")
            break
        fi
    done
done

# ---------------------------------------------------------------------------
# Bundle WebKitGTK 4.1, GTK 3, audio-only libmpv.so.2, and libxdo.so.3 via
# linuxdeploy + Tauri's linuxdeploy-plugin-gtk.sh
# ---------------------------------------------------------------------------
echo "==> Deploying GTK 3 + WebKitGTK 4.1 + audio-only libmpv + libxdo via linuxdeploy..."
PLUGIN_DIR="$TARGET_DIR/linuxdeploy-plugins"
rm -rf "$PLUGIN_DIR"
mkdir -p "$PLUGIN_DIR"
cp "$GTK_PLUGIN" "$PLUGIN_DIR/linuxdeploy-plugin-gtk.sh"
chmod +x "$PLUGIN_DIR/linuxdeploy-plugin-gtk.sh"

# Pre-place our audio-only libmpv and pass MPV_PREFIX/lib first in LD_LIBRARY_PATH so
# linuxdeploy never accidentally resolves a host 300-lib distro libmpv.so.2.
install -m 0755 "$MPV_SO_SRC" "$APPDIR/usr/lib/libmpv.so.2"
install -m 0755 "$XDO_SO_SRC" "$APPDIR/usr/lib/libxdo.so.3"

PATH="$PLUGIN_DIR:$PATH" \
LD_LIBRARY_PATH="$MPV_PREFIX/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
NO_STRIP=true \
DEPLOY_GTK_VERSION=3 \
APPIMAGE_EXTRACT_AND_RUN=1 \
    "$LINUXDEPLOY_BIN" \
    --appimage-extract-and-run \
    --appdir "$APPDIR" \
    --executable "$APPDIR/usr/bin/soulbeet-desktop" \
    --desktop-file "$APPDIR/usr/share/applications/org.soulbeet.Desktop.desktop" \
    --icon-file "$APPDIR/usr/share/icons/hicolor/scalable/apps/org.soulbeet.Desktop.svg" \
    --library "$APPDIR/usr/lib/libmpv.so.2" \
    --library "$APPDIR/usr/lib/libxdo.so.3" \
    "${WEBKIT_DEPLOY_ARGS[@]}" \
    --plugin gtk

# Guarantee our audio-only libmpv.so.2 and libxdo.so.3 are the exact files in AppDir/usr/lib
# and remove any versioned duplicate (e.g. libmpv.so.2.3.0) if created.
find "$APPDIR/usr/lib" -maxdepth 1 \( -type f -o -type l \) -name 'libmpv.so.2.*' -delete
install -m 0755 "$MPV_SO_SRC" "$APPDIR/usr/lib/libmpv.so.2"
install -m 0755 "$XDO_SO_SRC" "$APPDIR/usr/lib/libxdo.so.3"

# Deduplicate identical .so copies (e.g. libfoo.so / libfoo.so.X / libfoo.so.X.Y.Z created when
# linuxdeploy dereferences symlinks) into symlinks to save ~20 MB in AppDir.
python3 - "$APPDIR/usr/lib" <<'PY'
import hashlib, os, sys

libdir = sys.argv[1]
by_hash = {}
for name in sorted(os.listdir(libdir)):
    path = os.path.join(libdir, name)
    if os.path.islink(path) or not os.path.isfile(path) or ".so" not in name:
        continue
    h = hashlib.sha256(open(path, "rb").read()).hexdigest()
    by_hash.setdefault(h, []).append(name)

saved = 0
for names in by_hash.values():
    if len(names) < 2:
        continue
    # Keep the shortest SONAME-like name (e.g. libfoo.so.0 over libfoo.so.0.1.2)
    names.sort(key=lambda n: (n.endswith(".so"), len(n), n))
    canonical = names[0]
    for dup in names[1:]:
        dup_path = os.path.join(libdir, dup)
        saved += os.path.getsize(dup_path)
        os.remove(dup_path)
        os.symlink(canonical, dup_path)
if saved:
    print(f"    deduplicated {saved / (1024 * 1024):.1f} MiB of identical .so copies")
PY

# ---------------------------------------------------------------------------
# Strip ONLY host display-server/Mesa/EGL/GL/Vulkan/audio-daemon/core-libc
# libraries that conflict with Fedora/Arch/Ubuntu host drivers. Keep non-driver
# X11 extension libs (libXtst, libXinerama, libXcomposite, libXdamage,
# libxcb-render, libwayland-cursor) bundled so Wayland-only KDE hosts work!
# ---------------------------------------------------------------------------
echo "==> Stripping host display-driver, Mesa/EGL/GL/Vulkan, audio-daemon, and core system libs..."
STRIP_CONFLICT_PATTERNS=(
    "libwayland-client.so*"
    "libwayland-egl.so*"
    "libwayland-server.so*"
    "libxcb.so*"
    "libxcb-dri*.so*"
    "libxcb-glx.so*"
    "libxcb-present.so*"
    "libxcb-sync.so*"
    "libxcb-shm.so*"
    "libxcb-xfixes.so*"
    "libxcb-randr.so*"
    "libxkbcommon*.so*"
    "libX11*.so*"
    "libXau.so*"
    "libXdmcp.so*"
    "libXext.so*"
    "libEGL*.so*"
    "libGL.so*"
    "libGLX*.so*"
    "libGLdispatch.so*"
    "libGLESv2.so*"
    "libdrm*.so*"
    "libgbm.so*"
    "libvulkan.so*"
    "libpipewire*.so*"
    "libpulse*.so*"
    "libasound.so*"
    "libdbus-1.so*"
    "libstdc++.so*"
    "libgcc_s.so*"
    "libc.so.*"
    "libm.so.*"
    "libdl.so.*"
    "libpthread.so.*"
    "librt.so.*"
    "libresolv.so.*"
    "libnss_*.so*"
    "libsystemd.so*"
)

for pat in "${STRIP_CONFLICT_PATTERNS[@]}"; do
    find "$APPDIR/usr/lib" -maxdepth 1 \( -type f -o -type l \) -name "$pat" -delete
done

# Set clean relative DT_RPATH pointing to AppDir/usr/lib on EVERY bundled ELF (main binary,
# WebKit helpers, shared libs, and GTK/GIO/GDK-Pixbuf modules) so AppRun never needs to leak
# a global LD_LIBRARY_PATH into external child processes like xdg-open or browsers.
echo "==> Setting relative DT_RPATH on all bundled binaries, WebKit helpers, and modules..."
APP_LIB_DIR="$(cd "$APPDIR/usr/lib" && pwd)"

patchelf --force-rpath --set-rpath '$ORIGIN/../lib' "$APPDIR/usr/bin/soulbeet-desktop"
for lib_elf in "$APP_LIB_DIR"/*.so*; do
    if [[ -f "$lib_elf" && ! -L "$lib_elf" ]]; then
        patchelf --force-rpath --set-rpath '$ORIGIN' "$lib_elf" 2>/dev/null || true
    fi
done

for helper in "${WEBKIT_STAGED_FILES[@]}"; do
    rel_to_lib="$(realpath --relative-to="$(dirname "$helper")" "$APP_LIB_DIR")"
    patchelf --force-rpath --set-rpath "\$ORIGIN/${rel_to_lib}" "$helper"
done

for mod_root in \
    "$APP_LIB_DIR/gio/modules" \
    "$APP_LIB_DIR/gdk-pixbuf-2.0" \
    "$APP_LIB_DIR/gtk-3.0"; do
    if [[ -d "$mod_root" ]]; then
        while IFS= read -r -d '' mod_so; do
            rel_to_lib="$(realpath --relative-to="$(dirname "$mod_so")" "$APP_LIB_DIR")"
            patchelf --force-rpath --set-rpath "\$ORIGIN:\$ORIGIN/${rel_to_lib}" "$mod_so" 2>/dev/null || true
        done < <(find "$mod_root" -type f -name '*.so' -print0)
    fi
done

# Replace linuxdeploy's symlinks/wrapper cleanly so cat > AppRun can never follow a symlink
rm -f "$APPDIR/AppRun" "$APPDIR/AppRun.wrapped" \
    "$APPDIR/org.soulbeet.Desktop.desktop" \
    "$APPDIR/org.soulbeet.Desktop.svg" \
    "$APPDIR/.DirIcon"
cp "$REPO_ROOT/desktop/packaging/org.soulbeet.Desktop.desktop" "$APPDIR/org.soulbeet.Desktop.desktop"
cp "$REPO_ROOT/desktop/packaging/org.soulbeet.Desktop.svg" "$APPDIR/org.soulbeet.Desktop.svg"
cp "$REPO_ROOT/desktop/packaging/org.soulbeet.Desktop.svg" "$APPDIR/.DirIcon"

# Write clean AppRun: no global LD_LIBRARY_PATH (all bundled ELFs use relative DT_RPATH,
# keeping xdg-open / external browsers isolated), source GTK hooks, and cd into $APPDIR/usr
# so binary-patched libwebkit2gtk-4.1 resolves ././.../webkit2gtk-4.1/WebKitWebProcess.
cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "${0}")")"
export APPDIR="$HERE"
export APPIMAGE_GTK_THEME="${APPIMAGE_GTK_THEME:-Adwaita:dark}"
export PATH="$HERE/usr/bin:$PATH"

for hook in "$HERE"/apprun-hooks/*.sh; do
    if [ -f "$hook" ]; then
        # shellcheck disable=SC1090
        source "$hook"
    fi
done

cd "$HERE/usr" || exit 1
exec "$HERE/usr/bin/soulbeet-desktop" "$@"
EOF
chmod +x "$APPDIR/AppRun"

# ---------------------------------------------------------------------------
# Strict post-build ELF & runtime resolution verification gate
# ---------------------------------------------------------------------------
echo "==> Verifying AppDir ELF linkage, WebKitGTK bundling, and isolation..."
APP_BIN="$APPDIR/usr/bin/soulbeet-desktop"
APP_LIB_DIR="$(cd "$APPDIR/usr/lib" && pwd)"

APP_DYN="$(readelf -d "$APP_BIN")"
if ! grep -Eq '\(RPATH\).*\$ORIGIN/\.\./lib' <<<"$APP_DYN"; then
    echo "ERROR: $APP_BIN is missing DT_RPATH=\$ORIGIN/../lib." >&2
    echo "$APP_DYN" >&2
    exit 1
fi

# Verify all key bundled libraries exist in AppDir/usr/lib
for required_lib in \
    libmpv.so.2 \
    libxdo.so.3 \
    libwebkit2gtk-4.1.so.0 \
    libjavascriptcoregtk-4.1.so.0 \
    libsoup-3.0.so.0 \
    libgtk-3.so.0; do
    if [[ ! -e "$APP_LIB_DIR/$required_lib" ]]; then
        echo "ERROR: required bundled library missing from AppDir/usr/lib: $required_lib" >&2
        exit 1
    fi
done

# Verify libwebkit2gtk-4.1.so.0 was binary-patched (/usr -> ././) for AppImage helper lookup
if ! grep -a -q '\./\./.*webkit2gtk-4\.1' "$APP_LIB_DIR/libwebkit2gtk-4.1.so.0"; then
    echo "ERROR: bundled libwebkit2gtk-4.1.so.0 was not binary-patched for relative helper paths." >&2
    exit 1
fi

# Verify main binary resolves core bundled libraries inside AppDir/usr/lib via DT_RPATH alone
# (with NO LD_LIBRARY_PATH set!)
LDD_OUT="$(env -u LD_LIBRARY_PATH ldd "$APP_BIN")"
if grep -q 'not found' <<<"$LDD_OUT"; then
    echo "ERROR: unresolved shared libraries in $APP_BIN:" >&2
    grep 'not found' <<<"$LDD_OUT" >&2
    exit 1
fi

for check_lib in libmpv.so.2 libxdo.so.3 libwebkit2gtk-4.1.so.0 libgtk-3.so.0 libsoup-3.0.so.0; do
    resolved="$(awk -v lib="$check_lib" '$1 == lib && !found { print $3; found=1 }' <<<"$LDD_OUT")"
    if [[ "$(readlink -f "${resolved:-/nonexistent}")" != "$(readlink -f "$APP_LIB_DIR/$check_lib")" ]]; then
        echo "ERROR: $check_lib resolved to '${resolved:-<none>}' instead of bundled '$APP_LIB_DIR/$check_lib'." >&2
        exit 1
    fi
    echo "    $check_lib -> $resolved ($(du -hL "$APP_LIB_DIR/$check_lib" | cut -f1))"
done

# Verify WebKitGTK helper processes also resolve cleanly via their relative DT_RPATH alone
for helper in "${WEBKIT_STAGED_FILES[@]}"; do
    HELPER_LDD="$(env -u LD_LIBRARY_PATH ldd "$helper")"
    if grep -q 'not found' <<<"$HELPER_LDD"; then
        echo "ERROR: unresolved shared libraries in WebKit helper $helper:" >&2
        grep 'not found' <<<"$HELPER_LDD" >&2
        exit 1
    fi
done

# Verify our audio-only libmpv.so.2 stayed lean (no accidental host FFmpeg/video mpv)
MPV_ALLOWED_REGEX='^(libc\.so\.6|libm\.so\.6|libdl\.so\.2|libpthread\.so\.0|librt\.so\.1|libgcc_s\.so\.1|libstdc\+\+\.so\.6|ld-linux-x86-64\.so\.2|ld-linux-aarch64\.so\.1|libz\.so\.1|libssl\.so\.3|libcrypto\.so\.3|libpulse\.so\.0|libasound\.so\.2|libfreetype\.so\.6|libfribidi\.so\.0|libharfbuzz\.so\.0)$'
MPV_NEEDED="$(readelf -d "$APP_LIB_DIR/libmpv.so.2" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p')"
MPV_UNEXPECTED="$(echo "$MPV_NEEDED" | grep -Ev "$MPV_ALLOWED_REGEX" || true)"
if [[ -n "$MPV_UNEXPECTED" ]]; then
    echo "ERROR: bundled libmpv.so.2 links non-allowlisted DT_NEEDED libraries:" >&2
    echo "$MPV_UNEXPECTED" >&2
    exit 1
fi

# Verify no Mesa/Wayland/X11 conflict libs remain in AppDir/usr/lib
for pat in "libwayland-client.so*" "libwayland-egl.so*" "libEGL*.so*" "libGL.so*" "libdrm*.so*" "libgbm.so*" "libvulkan.so*" "libpipewire*.so*"; do
    LEAKED="$(find "$APP_LIB_DIR" -maxdepth 1 \( -type f -o -type l \) -name "$pat")"
    if [[ -n "$LEAKED" ]]; then
        echo "ERROR: host graphics/display conflict library leaked into AppDir/usr/lib: $LEAKED" >&2
        exit 1
    fi
done

if [[ -n "${MAX_GLIBC:-}" ]]; then
    echo "==> Verifying max GLIBC symbol version <= ${MAX_GLIBC}..."
    for elf in \
        "$APP_BIN" \
        "$APP_LIB_DIR/libmpv.so.2" \
        "$APP_LIB_DIR/libxdo.so.3" \
        "$APP_LIB_DIR/libwebkit2gtk-4.1.so.0" \
        "$APP_LIB_DIR/libjavascriptcoregtk-4.1.so.0" \
        "$APP_LIB_DIR/libgtk-3.so.0" \
        "$APP_LIB_DIR/libsoup-3.0.so.0" \
        "${WEBKIT_STAGED_FILES[@]}"; do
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
