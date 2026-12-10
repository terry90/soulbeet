# Clients

Soulbeet ships three client surfaces backed by your Soulbeet server and Navidrome library: the Web Studio Player, the native Desktop app (Linux and Windows), and the Android + Android Auto app.

The Desktop and Android apps both embed `lib/client-core`, an offline-first Rust engine that mirrors your library into local SQLite (WAL mode with FTS5 full-text search), manages an LRU audio and artwork cache (`LosslessFlac`, `CellularOpus160`, or custom Navidrome transcode profiles), queues offline ratings and scrobbles in a mutation outbox, and connects to Soulbeet Connect.

## Web Studio Player

The built-in web UI browses your Navidrome library, loads cover art, scrobbles, and streams audio using scoped OpenSubsonic credentials (salt + MD5 token, never your plaintext password) returned by `/api/client/bootstrap`.

### Navidrome URL, built-in proxy, and CORS

When Soulbeet and Navidrome run on the same Docker network, `NAVIDROME_URL` is usually a container-internal address such as `http://navidrome:4533` that external browsers and phones cannot resolve directly.

- **Zero-config built-in proxy (default)**: Leave `NAVIDROME_PUBLIC_URL` unset. `/api/client/bootstrap` advertises `/api/navidrome-proxy`, and Soulbeet streams allowlisted OpenSubsonic `/rest/*` calls (browsing, cover art, scrobbles, and HTTP Range audio streams) to `NAVIDROME_URL` on the same origin. This requires no CORS headers, no mixed-content workarounds, and no extra exposed Navidrome port for Web, Desktop, or Android clients.
- **Direct-to-Navidrome mode (optional)**: Set `NAVIDROME_PUBLIC_URL` to a publicly reachable Navidrome URL (for example `http://192.168.1.50:4533` on a LAN or `https://navidrome.example.com` behind a reverse proxy) if you want clients to connect and stream directly from Navidrome instead of proxying through Soulbeet. When set, `/api/client/bootstrap` advertises `NAVIDROME_PUBLIC_URL`.
- **CORS note for direct mode**: If you set `NAVIDROME_PUBLIC_URL` on a different origin (different hostname, scheme, or port) from Soulbeet, ensure Navidrome or your reverse proxy allows cross-origin requests from your Soulbeet origin and avoids HTTPS-to-HTTP mixed content.

### Keyboard shortcuts

Global shortcuts are active whenever focus is outside text inputs, editable elements, and open modals:

| Shortcut | Action |
| --- | --- |
| `Ctrl+K` / `Cmd+K` | Open or close the Command Palette |
| `/` | Focus the search input (or navigate to Search) |
| `Space` | Play / Pause |
| `ArrowUp` / `ArrowDown` | Volume up / down (5% steps) |
| `ArrowLeft` / `ArrowRight` | Seek backward / forward 5 seconds |
| `Shift+ArrowLeft` / `Shift+ArrowRight` | Previous / Next track |
| `M` | Mute / Unmute |
| `S` | Star / Unstar current track |
| `1` to `5` | Rate current track (1 to 5 stars) |
| `P` | Keep (promote) active Discovery track |
| `X` | Drop current track (5-second undo for pending Discovery tracks, deletion guard preview for library tracks) |
| `R` | Start unified Radio from current track |
| `L` | Toggle Lyrics drawer (synced karaoke lyrics) |
| `Q` | Toggle Queue drawer |
| `I` | Toggle Inspector drawer |
| `Escape` | Close Command Palette, Downloads drawer, or active right-hand drawer |

### Audio Normalization (ReplayGain) & Web Media Session

- **ReplayGain volume normalization**: Configure `Track`, `Album`, `Auto` (uses album gain when playing an album context and track gain otherwise), or `Off`, plus a preamp offset in dB, under **Settings > Config > Audio & Loudness**. On same-origin streams (including the default built-in `/api/navidrome-proxy`), the Web Studio Player attaches a Web Audio API `GainNode` with smooth 20 ms gain ramps to support positive ReplayGain boosts; on cross-origin streams or suspended audio contexts, it falls back cleanly to `audio.volume`.
- **Web Media Session API (`navigator.mediaSession`)**: Publishes live track metadata, cover artwork, playback state, and seek position to OS lock screens, notification trays, Bluetooth headsets, and browser hardware media keys (Play, Pause, Previous, Next, Seek Backward/Forward, and Seek To).

### Reactive Real-Time Sync

All clients stay synchronized without manual page refreshes via monotonic server `DomainChanged` invalidation events broadcast over WebSocket (alongside instant optimistic curation patches for stars and ratings). Changes to library tracks, playlists, discovery triage, settings, and contextual mixes (including automatic moment-mix and seasonal boundary rollovers) propagate immediately across open Web, Desktop, and Android sessions.

### Endless Queue & Unified Start Radio

Endless continuous playback is enabled by default in the Web Studio Player, Desktop app, and Android app. Opening the Queue drawer (`Q`) or Queue sheet displays two sections:

- **`Up Next`:** Tracks you explicitly queued (`Manual`).
- **`Endless`:** Automatically appended continuation tracks with reason chips (`Sonic match`, `Similar vibe`, `Related artist`, `Same mood`, `Harmonic flow`, `Smooth tempo flow`, `Forgotten gem`, `From your favorites`), an ON/OFF toggle, a 3-way feel switcher (`Tight`, `Balanced`, `Adventurous`), and a **Refresh** button.

Dragging or moving an Endless track upward into `Up Next` promotes it to a manual queue item. Skipping a track early steers upcoming picks away from its sonic neighborhood and artist. All **Start Radio** buttons (track menus, album/artist headers, `R`, and Command Palette) use the unified Sonic + Graph engine (`POST /api/radio/start`). See [Endless](endless.md) for full details.

### Soulbeet Connect

Soulbeet Connect provides live multi-device presence and playback handoff over WebSocket (`WS /api/ws/connect?device_id=<id>&name=<name>&platform=<platform>`). Each signed-in Web, Desktop, or Android client announces its device and publishes `PlaybackSnapshot` updates so you can transfer the active track, queue (`Up Next` and `Endless` provenance), Endless state, and playback position between devices from the Connect picker in the player bar. Connect 2.0 remote control also supports `SetEndless` to toggle Endless mode on a remote device.

### 1-Tap Acquire & Play and On-Keep Archival Upgrade

From Studio Search, clicking play on a track you do not yet own runs the 1-tap Acquire & Play pipeline:

1. Soulbeet checks your Navidrome library first. If the track is already owned, playback starts immediately with zero downloads.
2. Otherwise Soulbeet searches enabled backends, prioritizing fast `Delivery::LossyOnly` sources when enabled and falling back to archival backends (such as Soulseek or Internet Archive).
3. Live stage events (`Acquiring -> Importing -> Indexing -> Ready`) stream over the user WebSocket, and playback starts automatically once Navidrome indexes the file.
4. Lossy fast acquisitions are recorded in `fast_acquisitions` without automatically re-downloading FLAC. If you later **Keep**, **Star**, or **Promote** the track, Soulbeet queues a low-priority background archival FLAC upgrade on an archival backend and replaces the file cleanly while preserving Navidrome identity, ratings, and playlists.

### Multi-Listener Deletion Guard

On shared Navidrome servers, deleting or dropping a library track runs the Multi-Listener Deletion Guard before touching disk. Any track starred, rated above 1 star, or kept in a playlist by another household listener is protected. When a track is protected or cannot be verified safely, the UI opens a guard preview modal explaining which listeners or checks blocked deletion.

## Native Desktop App (Linux & Windows)

The desktop client (`desktop/`) is a native offline-first studio player built with `dioxus-desktop` and the shared UI components.

### Architecture

- **UI shell**: `dioxus-desktop` window (`1360x860` default, `960x640` minimum) sharing the Refined Midnight Studio components and keyboard shortcuts with the web client.
- **In-process `client-core`**: local SQLite WAL library mirror, FTS5 instant search, delta-synced `track_sonic_neighbors` graph (`GET /api/client/sonic-neighbors`) for offline Sonic Endless playback, LRU offline audio/cover-art cache, offline curation/scrobble outbox, and Soulbeet Connect WebSocket.
- **Audio engine (`libmpv`)**: runs `libmpv2` on a dedicated worker thread with gapless next-track preloading (`gapless-audio=yes`, `prefetch-playlist=yes`), ReplayGain loudness normalization (`Track`, `Album`, or `Off`), and live decoder telemetry (codec, sample rate, format, bitrate).
- **OS media controls (`souvlaki`)**: integrates with Linux MPRIS2 over D-Bus and Windows SMTC for hardware media keys, lock screen controls, and desktop notifications.
- **Floating Mini-Player**: frameless, always-on-top `360x110` secondary window with drag handle, artwork, mono codec badge, transport controls, star toggle, context-aware Discovery Keep / Drop buttons, and a seekable progress rail.

### Sign-in and offline cache

The Setup view accepts either:

- **Username and password** against your Soulbeet server URL (exchanging credentials for an `auth_token` session cookie), or
- **Token sign-in** using a pasted Bearer token or `auth_token` session cookie.

Credentials are saved in the desktop app config directory with `0600` permissions on Unix. Tracks can be pinned explicitly for offline listening; unpinned cached tracks are evicted LRU when the configured cache budget is exceeded. Toggling Offline Only mode restricts playback and browsing to locally cached tracks.

### System dependencies (Linux development)

Running `cargo run -p desktop` locally during development requires development headers for `libmpv`, `libxdo`, WebKitGTK 4.1, GTK 3, D-Bus, and OpenSSL:

- **Debian / Ubuntu**: `libmpv-dev libxdo-dev libwebkit2gtk-4.1-dev libgtk-3-dev libdbus-1-dev libssl-dev`
- **Fedora**: `mpv-libs-devel libxdo-devel webkit2gtk4.1-devel gtk3-devel dbus-devel openssl-devel`
- **Arch Linux**: `mpv xdotool webkit2gtk-4.1 gtk3 dbus openssl`

### Running and packaging

Run from the repository root:

```bash
cargo run -p desktop
```

Run desktop unit tests:

```bash
cargo test -p desktop
```

Package a fully self-contained Linux AppImage (builds a lean audio-only `libmpv.so.2` with static audio FFmpeg + HTTPS/TLS, bundles `libmpv.so.2`, `libxdo.so.3`, GTK 3, WebKitGTK 4.1, and WebKit helper processes via `linuxdeploy` + `linuxdeploy-plugin-gtk.sh` while excluding host display/Mesa drivers, verifies ELF linkage, and invokes `appimagetool` to produce `target/Soulbeet-x86_64.AppImage`):

```bash
./desktop/packaging/build-linux-appimage.sh
```

Package a self-contained single-file Linux Flatpak bundle (uses `org.gnome.Platform//50` for WebKitGTK 4.1 + GTK 3 + Wayland/Mesa drivers, and bundles audio-only `libmpv.so.2` + `libxdo.so.3` inside `/app/lib`):

```bash
./desktop/packaging/build-linux-flatpak.sh
```

Prebuilt Linux AppImage (`soulbeet-<tag>-linux-x86_64.AppImage`), Linux Flatpak bundle (`soulbeet-<tag>-linux-x86_64.flatpak`), Android APK, and Windows (`soulbeet-<tag>-windows-x86_64.zip`, bundled with `libmpv-2.dll`) binaries are attached to every GitHub Release alongside `SHA256SUMS.txt`.

- **Linux AppImage**: fully self-contained (bundles audio-only `libmpv.so.2`, `libxdo.so.3`, GTK 3, and WebKitGTK 4.1; built against `glibc 2.35` for Ubuntu 22.04+, Debian 12+, Fedora GNOME/KDE, and Arch).
- **Linux Flatpak**: `flatpak install --user soulbeet-<tag>-linux-x86_64.flatpak` (sandboxed GNOME 50 runtime with native portal and Wayland/Mesa integration).

## Android & Android Auto

The Android client (`android/`, `minSdk = 26`, `targetSdk = 36`) is a multi-module Gradle project wrapping the same Rust `client-core` engine.

### Architecture

- **`:core-bindings`**: cross-compiled `libclient_core.so` JNI libraries (`arm64-v8a`, `armeabi-v7a`, `x86_64`) and generated UniFFI Kotlin bindings (`org.soulbeet.core`).
- **`:android-media`**: Media3 ExoPlayer playback service (`SoulbeetMediaLibraryService`) with ReplayGain loudness normalization (`Track`, `Album`, `Auto` with album-context detection, or `Off`, plus preamp dB), Android Auto browse tree (`AutoBrowseTree`), custom actions (`AutoCustomActions`), background sync worker (`OfflineSyncWorker`), scrobble tracking (`ScrobbleTracker`), local cover art provider (`CoverArtContentProvider`), and cache-aware streaming (`SoulbeetDataSourceFactory`).
- **`:app`**: Jetpack Compose phone UI (`Home`, `Discover`, `Search`, `Library`, `NowPlayingSheet`, `OnboardingScreen`, `SettingsSheet`) with 5-second undo drop handling and synced lyrics.

### Android Auto

Android Auto exposes a 4-tab media browser (`For You`, `Playlists`, `Library`, `Radio`) backed entirely by local SQLite queries in `client-core` so browsing works with zero network latency and continues working offline:

- **For You**: pending Discovery triage shortcut, active Moment Mixes, and Seasonal Packs.
- **Playlists**: synced Navidrome playlists.
- **Library**: Offline tracks, Recent albums, and A-Z artist buckets (`A-D`, `E-H`, `I-L`, `M-P`, `Q-T`, `U-Z / #`).
- **Radio**: quick-launch unified Start Radio stations powered by the Sonic + Graph engine (online) or synced sonic neighbor graph and local metadata (offline).

Voice search resolves against the local FTS5 index, and the last playback session is persisted in SQLite for automatic resumption on car ignition. `SoulbeetMediaLibraryService` runs **headless Endless continuation** directly inside the media service (no phone UI required), querying `/api/endless/next` with a 1.5-second timeout and seamlessly falling back to the local `track_sonic_neighbors` table or local metadata when offline.

### Offline sync and credential storage

- **Background sync**: `OfflineSyncWorker` (Android WorkManager) drains the offline scrobble/curation outbox, refreshes the local SQLite mirror from Soulbeet and Navidrome, delta-syncs compact top-15 sonic neighbor edges into `track_sonic_neighbors` (`GET /api/client/sonic-neighbors?since_version=<v>`) for offline Endless playback, and runs Wi-Fi auto-cache pinning rules (defaulting to `CellularOpus160` on mobile data and `LosslessFlac` on Wi-Fi, configurable in settings).
- **Encrypted credentials**: session secrets (`auth_token`, `subsonic_token`, `subsonic_salt`) are encrypted with an Android Keystore AES-256-GCM key (`SecretCipher`) before being stored in DataStore Preferences.

### Building the Android app

Prerequisites: Rust Android targets, `cargo-ndk` (`cargo install cargo-ndk`), Android NDK (auto-discovered from `ANDROID_NDK_HOME` or `~/Android/Sdk/ndk/`), and Android SDK (API 36).

1. Cross-compile `client-core` JNI `.so` libraries and generate the UniFFI Kotlin bindings:

```bash
./scripts/build-android-core.sh
```

(Pass `--profile debug` or `--abis "arm64-v8a"` for faster local iteration.)

2. Run Android unit tests and build the debug APK:

```bash
cd android
./gradlew testDebugUnitTest
./gradlew :app:assembleDebug
```

The built APK lands in `android/app/build/outputs/apk/debug/`.

### Prebuilt releases, release signing, and Google Play publishing

Every GitHub Release attaches an installable Android APK alongside `SHA256SUMS.txt`. To publish release-signed APKs (`soulbeet-<tag>-android.apk`) and signed Android App Bundles (`.aab`) instead of debug-signed APKs (`soulbeet-<tag>-android-debug.apk`), configure all four signing secrets in GitHub Actions: `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, and `ANDROID_KEY_PASSWORD`. Local Gradle builds continue to work without any signing environment variables.

To enable automated Google Play uploads on every signed release, add the `GOOGLE_PLAY_SERVICE_ACCOUNT_JSON` repository secret containing the JSON key for a Google Play Console API service account with release permissions on `soulbeet.insynia.fr`:

- Prerelease tags (such as `v1.0.0-alpha-1`) automatically upload to the `alpha` (closed testing) track; stable tags (`v1.0.0`) default to `beta`.
- Manual `workflow_dispatch` runs accept `play_track` (`auto`, `internal`, `alpha`, `beta`, `production`, `skip`) and `play_status` (`completed` or `draft`). While the app is still in Play Console's initial Draft state before first review approval, either dispatch with `play_status=draft` or set repository variable `GOOGLE_PLAY_DEFAULT_STATUS=draft`.
- Note that Google Play requires uploading the very first signed `.aab` manually in Play Console to enroll the app in Play App Signing before API uploads succeed.
