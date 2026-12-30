# syntax=docker/dockerfile:1
# Tier selector. Sourced from build/tiers/${TIER}.env in the beets-builder
# stage. Defaults to `light` so a plain `docker build .` preserves the
# pre-tiering image shape (FR-16-07).
ARG TIER=light

# Build Tailwind CSS in the official Node 22 image (runs in parallel with Rust setup).
# The lockfile lists the oxide and lightningcss native packages of every platform,
# and npm ci installs the one for this arch (amd64 or arm64).
FROM node:22-bookworm-slim AS css-builder
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/assets/input.css ./web/assets/input.css
COPY web/src ./web/src
COPY ui/src ./ui/src
COPY desktop/src ./desktop/src
RUN npx @tailwindcss/cli -i ./web/assets/input.css -o ./web/assets/tailwind.css

# Build Stage
FROM rust:1.91-bookworm AS builder
ARG TARGETARCH

# Install build dependencies
RUN apt-get -o Acquire::Retries=5 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 update \
  && apt-get -o Acquire::Retries=5 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 install -y --no-install-recommends \
  pkg-config \
  libssl-dev \
  && rm -rf /var/lib/apt/lists/*

# Install Dioxus CLI
RUN --mount=type=cache,id=cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=cargo-git,target=/usr/local/cargo/git \
    cargo install dioxus-cli@0.7.4 --locked

# Create app directory
WORKDIR /app

# Copy dependency files first for caching
COPY Cargo.toml Cargo.lock ./
COPY api/Cargo.toml api/
COPY desktop/Cargo.toml desktop/
COPY ui/Cargo.toml ui/
COPY web/Cargo.toml web/
COPY lib/shared/Cargo.toml lib/shared/
COPY lib/soulbeet/Cargo.toml lib/soulbeet/
COPY lib/client-core/Cargo.toml lib/client-core/
COPY lib/i18n/Cargo.toml lib/i18n/
COPY tools/i18n-sync/Cargo.toml tools/i18n-sync/
COPY tools/catalog-builder/Cargo.toml tools/catalog-builder/

# Copy source code
COPY . .

# Copy compiled Tailwind CSS from the Node 22 stage
COPY --from=css-builder /app/web/assets/tailwind.css ./web/assets/tailwind.css

# The build's id, which an open tab compares with its own to tell that the
# server was updated (api/build.rs). .git is not in the build context, so CI
# passes the commit: --build-arg BUILD_ID=$(git rev-parse --short HEAD).
# Without it the id is the version plus a hash of the Rust sources.
ARG BUILD_ID

# Build the application with BuildKit Cargo caches, then copy the bundle out of
# the mounted /app/target directory so the runtime stage can copy it.
RUN --mount=type=cache,id=cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=cargo-git,target=/usr/local/cargo/git \
    --mount=type=cache,id=cargo-target-${TARGETARCH},target=/app/target,sharing=locked \
    rm -rf /app/target/dx/web/release/web /out/server \
    && dx bundle --package web --release \
    && mkdir -p /out \
    && cp -a /app/target/dx/web/release/web /out/server

# Create empty directories for data and beets-plugin drop-in to be copied to
# runtime. The /empty_plugins copy guarantees /data/beets-plugins exists even
# when the user does not mount anything over it (Pitfall 4 mitigation).
RUN mkdir -p /empty_data /empty_plugins \
  && chmod 0755 /empty_data /empty_plugins

FROM python:3.11-slim-bookworm AS beets-builder

# Re-declare so the ARG is in scope within this stage (Dockerfile ARG scoping).
ARG TIER=light

RUN apt-get -o Acquire::Retries=5 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 update \
  && apt-get -o Acquire::Retries=5 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 install -y --no-install-recommends \
  build-essential \
  && rm -rf /var/lib/apt/lists/*

# Create a virtual environment for beets
ENV VIRTUAL_ENV=/opt/venv
RUN python3 -m venv $VIRTUAL_ENV
ENV PATH="$VIRTUAL_ENV/bin:$PATH"

# Pull the tier manifest. It exports BEETS_EXTRAS, BEETS_PLUGINS, FPCALC,
# FFMPEG. The first two are consumed below; FPCALC and FFMPEG are reserved
# for plans 16-02 (chroma-native stage) and 16-03 (static ffmpeg COPY).
COPY build/tiers/${TIER}.env /tmp/tier.env

# Install beets and dependencies. Quote "beets${BEETS_EXTRAS}" so the shell
# does not glob the `[...]` extras list for medium / full tiers. The constraints
# file pins beets/numpy/lap so the numpy <-> lap C-ABI is reproducible and can
# never drift into a mismatched pair that aborts every `beet` call (issue #66).
COPY build/requirements-beets.txt /tmp/requirements-beets.txt
RUN pip install --no-cache-dir --retries 5 --timeout 60 wheel
RUN . /tmp/tier.env \
  && pip install --no-cache-dir --retries 5 --timeout 60 -c /tmp/requirements-beets.txt \
       "beets${BEETS_EXTRAS}" requests musicbrainzngs

# Prune the venv. beets 2.11 declares numba/scipy as deps but never imports
# them (only lap + numpy in autotag/match.py). Stripping these and the venv
# bootstrap tools (pip/wheel/setuptools, never used at runtime) reclaims
# hundreds of MB. Drop test suites, docs, and locale files, then pre-compile
# .pyc bytecode so distroless / non-root containers never have to re-parse
# thousands of .py files on every beet / probe.py launch (slow on NAS CPUs).
# Keep the *.dist-info metadata: some packages read their own version from it
# at import time (httpx2 via pylast breaks lastgenre without it, issue #82).
# The .pyc files are hash-based (-f replaces the timestamp-based ones pip
# wrote): they stay valid when a build rewrites the file times in the layers
# (SOURCE_DATE_EPOCH with rewrite-timestamp), which timestamp-based ones do not.
RUN pip uninstall -y numba llvmlite scipy pip wheel setuptools \
  && find /opt/venv/lib/python3.11/site-packages -type d \( \
       -name tests -o -name test -o -name testing \
       -o -name docs -o -name doc -o -name examples \
       -o -name locale \
     \) -prune -exec rm -rf {} + \
  && python3 -m compileall -q -f --invalidation-mode unchecked-hash /opt/venv/lib/python3.11/site-packages

# Template beets_config.yaml's `plugins:` line from BEETS_PLUGINS, and ensure
# `pluginpath:` is present. The sed pattern is anchored to `^plugins:` so the
# other top-level blocks (replaygain, musicbrainz, etc.) survive untouched.
COPY beets_config.yaml /tmp/beets_config.yaml
RUN . /tmp/tier.env \
  && sed -i "s|^plugins:.*|plugins: ${BEETS_PLUGINS}|" /tmp/beets_config.yaml \
  && (grep -q "^pluginpath:" /tmp/beets_config.yaml \
        || echo "pluginpath: /data/beets-plugins" >> /tmp/beets_config.yaml) \
  && cp /tmp/beets_config.yaml /beets_config.yaml

# Pre-compile bundled plugins with the same CPython 3.11 interpreter.
COPY beets_plugins /opt/beets-plugins
RUN python3 -m compileall -q -f --invalidation-mode unchecked-hash /opt/beets-plugins

# rewrite shebang line in the executable script.
RUN sed -i '1s|^.*$|#!/usr/bin/python3|' $VIRTUAL_ENV/bin/beet

# --- YouTube Music helper packages: yt-dlp, ytmusicapi and the deno JS runtime ---
# Only when the tier sets YTDLP=true (full). They go in a tree of their own, /opt/ytdlp, apart
# from beets' venv, so neither one's pins touch the other's. Same base as beets-builder, for the
# runtime's CPython 3.11. /out is empty for the other tiers, so their images do not grow.
FROM python:3.11-slim-bookworm AS ytdlp-builder
ARG TIER=light
COPY build/tiers/${TIER}.env /tmp/tier.env
COPY build/requirements-ytdlp.txt /tmp/requirements-ytdlp.txt
RUN . /tmp/tier.env \
  && mkdir -p /out \
  && if [ "${YTDLP}" = "true" ]; then \
       site=/out/opt/ytdlp/lib/python3.11/site-packages \
       && pip install --no-cache-dir --retries 5 --timeout 60 --no-deps --require-hashes --only-binary=:all: \
            --target "$site" -r /tmp/requirements-ytdlp.txt \
       && mkdir -p /out/opt/ytdlp/bin \
       && mv "$site/bin/deno" /out/opt/ytdlp/bin/deno \
       && rm -rf "${site:?}/bin" "${site:?}/share" "${site:?}/deno" "${site:?}"/deno-*.dist-info \
       && find "$site" -type d \( -name tests -o -name test -o -name docs -o -name doc \) \
            -prune -exec rm -rf {} + \
       && python3 -m compileall -q -f --invalidation-mode unchecked-hash -s /out "$site" ; \
     fi

# --- Endless sonic analysis worker: onnxruntime, numpy, and Discogs-EffNet ONNX model ---
# Only when the tier sets SONIC=true (full). Installed in its own tree at /opt/sonic, apart
# from beets' /opt/venv and /opt/ytdlp so numpy/protobuf pins never collide. Same base as
# beets-builder for the runtime's CPython 3.11. /out is empty for light/medium (0 bytes added).
FROM python:3.11-slim-bookworm AS sonic-builder
ARG TIER=light

# Layer 1: Python dependencies (cached independently of model and worker changes).
COPY build/tiers/${TIER}.env /tmp/tier.env
COPY build/requirements-sonic.txt /tmp/requirements-sonic.txt
RUN . /tmp/tier.env \
  && mkdir -p /out \
  && if [ "${SONIC}" = "true" ]; then \
       site=/out/opt/sonic/lib/python3.11/site-packages \
       && pip install --no-cache-dir --retries 5 --timeout 60 --no-deps --require-hashes --only-binary=:all: \
            --target "$site" -r /tmp/requirements-sonic.txt \
       && rm -rf "${site:?}/bin" \
       && find "$site" -type d \( -name tests -o -name test -o -name docs -o -name doc -o -name include \) \
            -prune -exec rm -rf {} + \
       && python3 -m compileall -q -f --invalidation-mode unchecked-hash -s /out "$site" ; \
     fi

# Layer 2: Essentia ONNX models (cached across worker.py edits).
COPY build/sonic/model.sha256 /tmp/model.sha256
COPY build/sonic/fetch_models.py /tmp/fetch_models.py
RUN . /tmp/tier.env \
  && if [ "${SONIC}" = "true" ]; then \
       python3 /tmp/fetch_models.py --sha256-file /tmp/model.sha256 --output-dir /out/opt/sonic/models \
       && (cd /out/opt/sonic/models && grep -v '^[[:space:]]*#' /tmp/model.sha256 | grep -v '^[[:space:]]*$' | sha256sum -c -) ; \
     fi

# Layer 3: Sonic worker script and bytecode compilation.
COPY build/sonic/worker.py /tmp/sonic-worker.py
RUN . /tmp/tier.env \
  && if [ "${SONIC}" = "true" ]; then \
       mkdir -p /out/opt/sonic \
       && cp /tmp/sonic-worker.py /out/opt/sonic/worker.py \
       && chmod 0755 /out/opt/sonic/worker.py \
       && python3 -m compileall -q -f --invalidation-mode unchecked-hash -s /out /out/opt/sonic/worker.py ; \
     fi

# Static ffmpeg binaries (consumed by chroma-native when FFMPEG=true).
# Declared before chroma-native so the bind-mount forward-reference resolves.
FROM docker.io/mwader/static-ffmpeg:8.1.2 AS ffmpeg-stage

# fpcalc from the AcoustID release: one static binary of a few MB with its own
# audio decoders. Debian's fpcalc needed libchromaprint and the libav* stack
# (about 170 MB). That libchromaprint also made pyacoustid fingerprint through
# audioread, which has no decoder in the medium image, so every fingerprint
# failed. With fpcalc alone, pyacoustid runs fpcalc. The x86_64 binary is
# fully static; the arm64 one needs only glibc and libstdc++, which the
# runtime image has. To update: change the version and both sha256 values.
FROM scratch AS fpcalc-release
ADD --checksum=sha256:c968ad4a0821592a79b158fb2e1f46cbe0a22a0a1dbc0743c67d68e75d15d2bb \
    https://github.com/acoustid/chromaprint/releases/download/v1.6.2/chromaprint-fpcalc-1.6.2-linux-x86_64.tar.gz /amd64.tar.gz
ADD --checksum=sha256:3aa1498126ed272d805bc9d081c77965c9e1e1a0891bb112c13b56ef2ad47bad \
    https://github.com/acoustid/chromaprint/releases/download/v1.6.2/chromaprint-fpcalc-1.6.2-linux-arm64.tar.gz /arm64.tar.gz

# --- Chroma native binaries (fpcalc, and static ffmpeg + ffprobe) ---
# Empty for TIER=light (FPCALC=false, FFMPEG=false).
FROM --platform=$TARGETPLATFORM debian:bookworm-slim AS chroma-native
ARG TIER
ARG TARGETARCH
COPY build/tiers/${TIER}.env /tmp/tier.env
RUN --mount=type=bind,from=ffmpeg-stage,target=/ffmpeg-src \
    --mount=type=bind,from=fpcalc-release,target=/fpcalc-src \
    . /tmp/tier.env \
  && case "${TARGETARCH}" in \
       amd64|arm64) ;; \
       *) echo "unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
     esac \
  && mkdir -p /out/usr/bin /out/usr/local/bin \
  && if [ "${FPCALC}" = "true" ]; then \
       tar -xzf "/fpcalc-src/${TARGETARCH}.tar.gz" -C /out/usr/bin --strip-components=1 \
            --no-same-owner --wildcards '*/fpcalc' \
       && chmod 0755 /out/usr/bin/fpcalc ; \
     fi \
  && if [ "${FFMPEG}" = "true" ]; then \
       cp /ffmpeg-src/ffmpeg /out/usr/local/bin/ffmpeg \
       && cp /ffmpeg-src/ffprobe /out/usr/local/bin/ffprobe \
       && chmod 0755 /out/usr/local/bin/ffmpeg /out/usr/local/bin/ffprobe ; \
     fi

# --- tini: PID 1 reaps beet and plugin subprocesses and forwards signals ---
FROM --platform=$TARGETPLATFORM debian:bookworm-slim AS tini
RUN apt-get -o Acquire::Retries=5 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 update \
    && apt-get -o Acquire::Retries=5 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 install -y --no-install-recommends tini \
    && rm -rf /var/lib/apt/lists/*

# --- RUNTIME STAGE ---
FROM gcr.io/distroless/python3-debian12

COPY --from=tini /usr/bin/tini-static /tini

# fpcalc at /usr/bin/ for chroma (medium/full), plus static ffmpeg + ffprobe
# at /usr/local/bin/ when TIER=full.
# Empty when TIER=light; populated for medium/full.
COPY --from=chroma-native /out/ /

# Copy beets virtual environment
COPY --from=beets-builder /opt/venv /opt/venv

# The YouTube Music helper's packages and deno at /opt/ytdlp when TIER=full; nothing otherwise.
COPY --from=ytdlp-builder /out/ /

# The Endless sonic worker, onnxruntime, and Discogs-EffNet model at /opt/sonic when TIER=full; nothing otherwise.
COPY --from=sonic-builder /out/ /

# Working directory
WORKDIR /app

# Copy artifacts from builder
COPY --from=builder /out/server /app/server
# Ship the templated beets_config.yaml from the beets-builder stage rather
# than the raw committed file, so the `plugins:` line matches the active tier.
COPY --from=beets-builder /beets_config.yaml /app/beets_config.yaml

# Plugins that ship with the image (pre-compiled in beets-builder). They live
# outside /data because every deployment bind-mounts /data, which would hide
# anything baked underneath it.
COPY --from=beets-builder /opt/beets-plugins /opt/beets-plugins

# Copy empty data directory to ensure /data exists
COPY --from=builder /empty_data /data
# Pre-create /data/beets-plugins so beets does not silently no-op pluginpath
# lookups when the user has not mounted anything (Pitfall 4 mitigation).
COPY --from=builder /empty_plugins /data/beets-plugins

ENV PATH="/opt/venv/bin:/usr/local/bin:$PATH"

ENV PYTHONPATH="/opt/venv/lib/python3.11/site-packages"

ENV DATABASE_URL=sqlite:/data/soulbeet.db
ENV SOULBEET_SETUP_VERSION=1
ENV PORT=9765
ENV IP=0.0.0.0

# beets (confuse) derives its config dir from $HOME; without it the fallback is
# "/" and non-root containers (user: 1000:1000) fail with
# PermissionError: '/.config'. /tmp is writable for any uid.
ENV HOME=/tmp

# Expose the port
EXPOSE 9765

HEALTHCHECK --interval=30s --timeout=5s --start-period=60s --retries=3 \
  CMD ["/usr/bin/python3", "-c", "import os, urllib.request; port = os.environ.get('PORT', '9765'); urllib.request.urlopen(f'http://127.0.0.1:{port}/healthz', timeout=5)"]

ENTRYPOINT ["/tini", "--", "/app/server/server"]