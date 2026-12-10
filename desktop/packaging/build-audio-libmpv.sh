#!/usr/bin/env bash
set -euo pipefail

# Builds a lean, self-contained, audio-only `libmpv.so.2` (with static audio-only
# FFmpeg, static stub libplacebo, and static libass embedded and symbol-hidden)
# into MPV_PREFIX so Linux AppImages and Flatpaks do not depend on host mpv or
# host FFmpeg/video libraries.
#
# Environment variables:
#   MPV_PREFIX        Install prefix (default: <repo>/target/audio-mpv-prefix)
#   MPV_BUILD_ROOT    Scratch build/download dir (default: <repo>/target/audio-mpv-build)
#   MPV_SRC_CACHE     Optional tarball cache dir (default: <MPV_BUILD_ROOT>/downloads)
#   JOBS              Parallel build jobs (default: nproc)

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"

MPV_PREFIX="${MPV_PREFIX:-$TARGET_DIR/audio-mpv-prefix}"
MPV_BUILD_ROOT="${MPV_BUILD_ROOT:-$TARGET_DIR/audio-mpv-build}"
MPV_SRC_CACHE="${MPV_SRC_CACHE:-$MPV_BUILD_ROOT/downloads}"
JOBS="${JOBS:-$(nproc)}"

FFMPEG_VER="7.1.1"
FFMPEG_URL="https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VER}.tar.xz"
FFMPEG_SHA256="733984395e0dbbe5c046abda2dc49a5544e7e0e1e2366bba849222ae9e3a03b1"

LIBPLACEBO_VER="7.349.0"
LIBPLACEBO_URL="https://code.videolan.org/videolan/libplacebo/-/archive/v${LIBPLACEBO_VER}/libplacebo-v${LIBPLACEBO_VER}.tar.gz"
LIBPLACEBO_SHA256="79120e685a1836344b51b13b6a5661622486a84e4d4a35f6c8d01679a20fbc86"

FAST_FLOAT_VER="6.1.6"
FAST_FLOAT_URL="https://github.com/fastfloat/fast_float/archive/refs/tags/v${FAST_FLOAT_VER}.tar.gz"
FAST_FLOAT_SHA256="4458aae4b0eb55717968edda42987cabf5f7fc737aee8fede87a70035dba9ab0"

LIBASS_VER="0.17.3"
LIBASS_URL="https://github.com/libass/libass/releases/download/${LIBASS_VER}/libass-${LIBASS_VER}.tar.xz"
LIBASS_SHA256="eae425da50f0015c21f7b3a9c7262a910f0218af469e22e2931462fed3c50959"

MPV_VER="0.39.0"
MPV_URL="https://github.com/mpv-player/mpv/archive/refs/tags/v${MPV_VER}.tar.gz"
MPV_SHA256="2ca92437affb62c2b559b4419ea4785c70d023590500e8a52e95ea3ab4554683"

STAMP_FILE="$MPV_PREFIX/.soulbeet-audio-mpv-stamp"
SCRIPT_SHA="$(sha256sum "${BASH_SOURCE[0]}" | awk '{print $1}')"
EXPECTED_STAMP="ffmpeg=${FFMPEG_VER};libplacebo=${LIBPLACEBO_VER};libass=${LIBASS_VER};mpv=${MPV_VER};script=${SCRIPT_SHA}"

if [[ -f "$STAMP_FILE" && "$(cat "$STAMP_FILE")" == "$EXPECTED_STAMP" && -f "$MPV_PREFIX/lib/libmpv.so.2" ]]; then
    echo "==> Reusing cached audio-only libmpv at $MPV_PREFIX"
    exit 0
fi

for tool in gcc g++ make meson ninja pkg-config curl tar xz readelf; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "ERROR: required build tool '$tool' not found on PATH." >&2
        exit 1
    fi
done

for pkg in openssl zlib libpulse alsa freetype2 fribidi harfbuzz; do
    if ! pkg-config --exists "$pkg"; then
        echo "ERROR: missing development package '$pkg' (needed to build audio-only libmpv)." >&2
        exit 1
    fi
done

mkdir -p "$MPV_PREFIX" "$MPV_BUILD_ROOT/src" "$MPV_SRC_CACHE"
MPV_PREFIX="$(cd "$MPV_PREFIX" && pwd)"
MPV_BUILD_ROOT="$(cd "$MPV_BUILD_ROOT" && pwd)"
MPV_SRC_CACHE="$(cd "$MPV_SRC_CACHE" && pwd)"

# Separate static staging prefix so static .a archives never leak into MPV_PREFIX/lib
STATIC_PREFIX="$MPV_BUILD_ROOT/static-prefix"
rm -rf "$STATIC_PREFIX" "$MPV_PREFIX"
mkdir -p "$STATIC_PREFIX" "$MPV_PREFIX"

fetch_verified() {
    local url="$1"
    local sha="$2"
    local filename="$3"
    local dest="$MPV_SRC_CACHE/$filename"

    if [[ -f "$dest" ]]; then
        if echo "${sha}  ${dest}" | sha256sum -c - >/dev/null 2>&1; then
            return 0
        fi
        rm -f "$dest"
    fi

    echo "==> Downloading $filename..."
    curl -fsSL "$url" -o "$dest.tmp"
    echo "${sha}  ${dest}.tmp" | sha256sum -c -
    mv "$dest.tmp" "$dest"
}

fetch_verified "$FFMPEG_URL" "$FFMPEG_SHA256" "ffmpeg-${FFMPEG_VER}.tar.xz"
fetch_verified "$LIBPLACEBO_URL" "$LIBPLACEBO_SHA256" "libplacebo-v${LIBPLACEBO_VER}.tar.gz"
fetch_verified "$FAST_FLOAT_URL" "$FAST_FLOAT_SHA256" "fast_float-${FAST_FLOAT_VER}.tar.gz"
fetch_verified "$LIBASS_URL" "$LIBASS_SHA256" "libass-${LIBASS_VER}.tar.xz"
fetch_verified "$MPV_URL" "$MPV_SHA256" "mpv-${MPV_VER}.tar.gz"

export PKG_CONFIG_PATH="$STATIC_PREFIX/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"

# ---------------------------------------------------------------------------
# 1. Static audio-only FFmpeg (LGPLv3 + OpenSSL 3 for HTTPS streaming)
# ---------------------------------------------------------------------------
echo "==> Building static audio-only FFmpeg ${FFMPEG_VER}..."
FFMPEG_SRC="$MPV_BUILD_ROOT/src/ffmpeg-${FFMPEG_VER}"
rm -rf "$FFMPEG_SRC"
tar -xJf "$MPV_SRC_CACHE/ffmpeg-${FFMPEG_VER}.tar.xz" -C "$MPV_BUILD_ROOT/src"

FFMPEG_ASM_FLAGS=()
if ! command -v nasm >/dev/null 2>&1 && ! command -v yasm >/dev/null 2>&1; then
    FFMPEG_ASM_FLAGS+=(--disable-x86asm)
fi

(
    cd "$FFMPEG_SRC"
    ./configure \
        --prefix="$STATIC_PREFIX" \
        --libdir="$STATIC_PREFIX/lib" \
        --enable-static \
        --disable-shared \
        --enable-pic \
        --enable-version3 \
        --enable-openssl \
        --enable-zlib \
        --enable-pthreads \
        --enable-network \
        --disable-programs \
        --disable-doc \
        --disable-debug \
        --disable-autodetect \
        --disable-avdevice \
        --disable-encoders \
        --disable-muxers \
        --disable-devices \
        --disable-hwaccels \
        --disable-bsfs \
        --disable-protocols \
        --disable-demuxers \
        --disable-decoders \
        --disable-parsers \
        --disable-filters \
        --enable-protocol="file,http,https,httpproxy,tls,tcp,crypto,async,cache,data,pipe,subfile" \
        --enable-demuxer="aac,ac3,aiff,ape,asf,au,caf,dsf,dts,eac3,flac,hls,iff,matroska,mlp,mov,mp3,mpc,mpc8,mpegts,ogg,pcm_*,shn,tak,truehd,tta,wav,wv" \
        --enable-decoder="aac,aac_fixed,aac_latm,ac3,ac3_fixed,adpcm_*,alac,ape,dca,dsd_*,eac3,flac,mlp,mp1,mp1float,mp2,mp2float,mp3,mp3adu,mp3adufloat,mp3float,mp3on4,mp3on4float,mpc7,mpc8,opus,pcm_*,shorten,speex,tak,truehd,tta,vorbis,wavpack,wmalossless,wmapro,wmav1,wmav2,wmavoice" \
        --enable-parser="aac,aac_latm,ac3,dca,flac,mlp,mpegaudio,opus,tak,vorbis" \
        --enable-filter="abuffer,abuffersink,aformat,anull,aresample,atempo,volume,loudnorm,equalizer,firequalizer,pan,channelmap,asplit,amix,acompressor,alimiter,dynaudnorm" \
        --extra-cflags="-O2 -fPIC -ffunction-sections -fdata-sections" \
        "${FFMPEG_ASM_FLAGS[@]}"
    make -j"$JOBS"
    make install
)

# ---------------------------------------------------------------------------
# 2. Static stub libplacebo (mpv 0.39 meson.build requires it; all GPU off)
# ---------------------------------------------------------------------------
echo "==> Building static stub libplacebo ${LIBPLACEBO_VER}..."
PLACEBO_SRC="$MPV_BUILD_ROOT/src/libplacebo-v${LIBPLACEBO_VER}"
rm -rf "$PLACEBO_SRC" "$MPV_BUILD_ROOT/src/fast_float-${FAST_FLOAT_VER}"
tar -xzf "$MPV_SRC_CACHE/libplacebo-v${LIBPLACEBO_VER}.tar.gz" -C "$MPV_BUILD_ROOT/src"
tar -xzf "$MPV_SRC_CACHE/fast_float-${FAST_FLOAT_VER}.tar.gz" -C "$MPV_BUILD_ROOT/src"
rm -rf "$PLACEBO_SRC/3rdparty/fast_float"
mv "$MPV_BUILD_ROOT/src/fast_float-${FAST_FLOAT_VER}" "$PLACEBO_SRC/3rdparty/fast_float"

meson setup "$PLACEBO_SRC/build" "$PLACEBO_SRC" \
    --prefix="$STATIC_PREFIX" \
    --libdir=lib \
    --buildtype=release \
    --default-library=static \
    -Dc_args="-O2 -fPIC -ffunction-sections -fdata-sections" \
    -Dcpp_args="-O2 -fPIC -ffunction-sections -fdata-sections" \
    -Dvulkan=disabled \
    -Dvk-proc-addr=disabled \
    -Dopengl=disabled \
    -Dgl-proc-addr=disabled \
    -Dd3d11=disabled \
    -Dglslang=disabled \
    -Dshaderc=disabled \
    -Dlcms=disabled \
    -Ddovi=disabled \
    -Dlibdovi=disabled \
    -Dxxhash=disabled \
    -Dunwind=disabled \
    -Ddemos=false \
    -Dtests=false \
    -Dbench=false \
    -Dfuzz=false
meson compile -C "$PLACEBO_SRC/build" -j "$JOBS"
meson install -C "$PLACEBO_SRC/build"

# ---------------------------------------------------------------------------
# 3. Static minimal libass (mpv 0.39 meson.build requires it)
# ---------------------------------------------------------------------------
echo "==> Building static minimal libass ${LIBASS_VER}..."
LIBASS_SRC="$MPV_BUILD_ROOT/src/libass-${LIBASS_VER}"
rm -rf "$LIBASS_SRC"
tar -xJf "$MPV_SRC_CACHE/libass-${LIBASS_VER}.tar.xz" -C "$MPV_BUILD_ROOT/src"

(
    cd "$LIBASS_SRC"
    CFLAGS="-O2 -fPIC -ffunction-sections -fdata-sections" \
    ./configure \
        --prefix="$STATIC_PREFIX" \
        --libdir="$STATIC_PREFIX/lib" \
        --enable-static \
        --disable-shared \
        --with-pic \
        --disable-asm \
        --disable-fontconfig \
        --disable-libunibreak \
        --disable-require-system-font-provider
    make -j"$JOBS"
    make install
)

# ---------------------------------------------------------------------------
# 4. Shared audio-only libmpv.so.2 (static deps baked in & hidden)
# ---------------------------------------------------------------------------
echo "==> Building audio-only libmpv ${MPV_VER}..."
MPV_SRC="$MPV_BUILD_ROOT/src/mpv-${MPV_VER}"
rm -rf "$MPV_SRC"
tar -xzf "$MPV_SRC_CACHE/mpv-${MPV_VER}.tar.gz" -C "$MPV_BUILD_ROOT/src"

meson setup "$MPV_SRC/build" "$MPV_SRC" \
    --prefix="$MPV_PREFIX" \
    --libdir=lib \
    --buildtype=release \
    --default-library=shared \
    --auto-features=disabled \
    -Dgpl=false \
    -Dcplayer=false \
    -Dlibmpv=true \
    -Dbuild-date=false \
    -Dc_args="-O2 -ffunction-sections -fdata-sections" \
    -Dc_link_args="-Wl,--exclude-libs,ALL -Wl,--gc-sections" \
    -Dgl=disabled \
    -Dlua=disabled \
    -Dpulse=enabled \
    -Dalsa=enabled \
    -Diconv=enabled \
    -Dzlib=enabled
meson compile -C "$MPV_SRC/build" -j "$JOBS"
meson install -C "$MPV_SRC/build"

# Strip unneeded symbols from the shared library to minimize bundle size
REAL_MPV_SO="$(readlink -f "$MPV_PREFIX/lib/libmpv.so.2")"
if command -v strip >/dev/null 2>&1; then
    strip --strip-unneeded "$REAL_MPV_SO"
fi

# Verify the produced libmpv.so.2 links ONLY expected universal/desktop host libraries
echo "==> Verifying audio-only libmpv.so.2 DT_NEEDED entries..."
NEEDED_LIBS="$(readelf -d "$REAL_MPV_SO" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p')"
echo "$NEEDED_LIBS" | sed 's/^/    /'

ALLOWED_REGEX='^(libc\.so\.6|libm\.so\.6|libdl\.so\.2|libpthread\.so\.0|librt\.so\.1|libgcc_s\.so\.1|libstdc\+\+\.so\.6|ld-linux-x86-64\.so\.2|ld-linux-aarch64\.so\.1|libz\.so\.1|libssl\.so\.3|libcrypto\.so\.3|libpulse\.so\.0|libasound\.so\.2|libfreetype\.so\.6|libfribidi\.so\.0|libharfbuzz\.so\.0)$'
BAD_LIBS="$(echo "$NEEDED_LIBS" | grep -Ev "$ALLOWED_REGEX" || true)"
if [[ -n "$BAD_LIBS" ]]; then
    echo "ERROR: audio-only libmpv.so.2 unexpectedly links non-allowlisted shared libraries:" >&2
    echo "$BAD_LIBS" >&2
    exit 1
fi

ls -lh "$REAL_MPV_SO"
printf '%s\n' "$EXPECTED_STAMP" > "$STAMP_FILE"
echo "==> Built self-contained audio-only libmpv at $MPV_PREFIX"
