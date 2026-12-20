# Clients

Soulbeet ships three client surfaces backed by your Soulbeet server and Navidrome library: the Web Studio Player, the native Desktop app (Linux, macOS, and Windows), and the Android + Android Auto app.

The Desktop and Android apps both embed `lib/client-core`, an offline-first Rust engine that mirrors your library into local SQLite (WAL mode with FTS5 full-text search), manages an LRU audio and artwork cache (`Smart Auto`, `LosslessFlac`, `CellularOpus160`, or custom Navidrome transcode profiles), queues offline ratings and scrobbles in a mutation outbox, and connects to Soulbeet Connect.

If the server cannot refresh the mix list, Desktop and Android keep the last synced mixes, their pins and songs downloaded just for those mixes. A successful refresh removes mixes that are no longer active.

## Web Studio Player

The web player uses the connection details returned by `/api/client/bootstrap` to browse your Navidrome library, play music, load covers and record plays. The server chooses a connection for each account.

### Studio workspace highlights

- **URL-synced tabs and navigation:** Library (`/library?tab=...`), Discover (`/discover?panel=...`), Activity (`/activity?tab=...`), and Settings (`/settings?tab=...`) stay synchronized with browser history so Back/Forward and bookmarks always land on the exact view.
- **Persistent desktop right drawer:** Keep **Up Next / Endless Queue** (`Q`), **synced karaoke Lyrics** (`L`), or the **Track Inspector** (`I`) docked alongside browsing on desktop viewports.
- **Unified Transfers drawer & Activity hub:** Track live downloads, 1-tap Acquire & Play stages, library imports, archival FLAC upgrades, and history in one place.
- **Inline star rating & fast curation:** Rate tracks inline or with `1` to `5`, favorite with `S`, triage pending Discovery tracks with `P` (Keep) and `X` (Drop with 5-second undo), and inspect or retag tracks in place from **Library > Library Care**.
- **Discover Studio:** Switch between **For You**, **Play a Mood**, **Living Mixes**, and **Your Sound**, or open any track's **Sound Profile & Similar** (`Sounds Like This` / `Drift From Here`). See [Discovery](discovery.md).
- **Web PWA Share Target:** When installed as a PWA (`manifest.webmanifest`), Soulbeet registers `/share-capture` as an OS share target so links shared from Spotify, YouTube Music, Deezer, or ListenBrainz open straight into Soulbeet for instant playback or library acquisition.
- **Clickable Share Notifications & opt-in Web Push:** When a household member shares tracks or an album with you, live alerts appear in the **Notifications** drawer (and as clickable native browser notifications if you opt in under **Settings > General & Playback > Browser Notifications**, requiring HTTPS and, on iOS, adding the PWA to the Home Screen). Opening any share notification or `/shared/:batch_id` deep-link launches the non-hijacking **"Shared With You"** preview (`Play Now`, `Play Next`, `Add to Queue`, `Open Album`) without interrupting what is currently playing.

### Navidrome URL, built-in proxy, and CORS

When Soulbeet and Navidrome run on the same Docker network, `NAVIDROME_URL` is usually a container-internal address such as `http://navidrome:4533` that external browsers and phones cannot resolve directly.

- **Zero-config built-in proxy (default):** Leave `NAVIDROME_PUBLIC_URL` unset. `/api/client/bootstrap` advertises `/api/navidrome-proxy`, and Soulbeet streams allowlisted OpenSubsonic `/rest/*` calls (browsing, cover art, scrobbles, and HTTP Range audio streams) to `NAVIDROME_URL` on the same origin. This requires no CORS headers, no mixed-content workarounds, and no extra exposed Navidrome port for Web, Desktop, or Android clients.
- **Optional direct connections**. Set `NAVIDROME_PUBLIC_URL` to the final Navidrome address reachable from the devices you use. Accounts with Navidrome credentials can connect there directly. Accounts that rely on a trusted user header still use `/api/navidrome-proxy`, even on the same server. See [Navidrome authentication](sso.md#reverse-proxy-header-authentication-and-navidrome-externalized-auth).
- **CORS note for direct mode:** If you set `NAVIDROME_PUBLIC_URL` on a different origin (different hostname, scheme, or port) from Soulbeet, ensure Navidrome or your reverse proxy allows cross-origin requests from your Soulbeet origin and avoids HTTPS-to-HTTP mixed content.

For streams that use your Soulbeet session, the desktop and Android players check the session again when reopening the stream after a seek. They send the session only to the built-in proxy for these requests. If sign-in works but playback fails, check the configured server address, including any path prefix. Use the final HTTPS address so the client can reach it without a redirect.

### Keyboard shortcuts

Global shortcuts are active across both Web and Desktop whenever focus is outside text inputs, editable elements, and open modals. Press `?` at any time to open the **Keyboard Shortcuts** reference modal:

| Shortcut | Action |
| --- | --- |
| `Ctrl+K` / `Cmd+K` | Open or close the Command Palette |
| `/` | Focus the search or filter input (or navigate to Search) |
| `?` | Open or close the Keyboard Shortcuts reference modal |
| `Space` | Play / Pause |
| `ArrowUp` / `ArrowDown` | Volume up / down (5% steps) |
| `ArrowLeft` / `ArrowRight` | Seek backward / forward 5 seconds |
| `Shift+ArrowLeft` / `Shift+ArrowRight` | Previous / Next track |
| `M` | Mute / Unmute |
| `S` | Favorite / Unfavorite current track |
| `1` to `5` | Rate current track (1 to 5 stars) |
| `P` | Keep (promote) active Discovery track |
| `X` | Drop current track (5-second undo for pending Discovery tracks, deletion guard preview for library tracks) |
| `R` | Start unified Radio from current track |
| `L` | Toggle Lyrics drawer (synced karaoke lyrics) |
| `Q` | Toggle Up Next / Endless Queue drawer |
| `I` | Toggle Track Inspector drawer |
| `Escape` | Close modal, Command Palette, Transfers drawer, or active right-hand drawer |

### Audio Normalization (ReplayGain) & Web Media Session

- **ReplayGain volume normalization:** Configure `Track`, `Album`, `Auto` (uses album gain when playing an album context and track gain otherwise), or `Off`, plus a preamp offset in dB, under **Settings > General & Playback > Audio & Loudness**. On same-origin streams (including the default built-in `/api/navidrome-proxy`), the Web Studio Player attaches a Web Audio API `GainNode` with smooth 20 ms gain ramps to support positive ReplayGain boosts; on cross-origin streams or suspended audio contexts, it falls back cleanly to `audio.volume`.
- **Web Media Session API (`navigator.mediaSession`):** Publishes live track metadata, cover artwork, playback state, and seek position to OS lock screens, notification trays, Bluetooth headsets, and browser hardware media keys (Play, Pause, Previous, Next, Seek Backward/Forward, and Seek To).

### Reactive Real-Time Sync

All clients stay synchronized without manual page refreshes via monotonic server `DomainChanged` invalidation events broadcast over WebSocket (alongside instant optimistic curation patches for stars and ratings). Changes to library tracks, playlists, discovery triage, settings, and contextual mixes (including automatic moment-mix and seasonal boundary rollovers) propagate immediately across open Web, Desktop, and Android sessions.

### Endless Queue & Unified Start Radio

Endless continuous playback is enabled by default in the Web Studio Player, Desktop app, and Android app. Opening the Queue drawer (`Q`) or Queue sheet displays two sections:

- **`Up Next`:** Tracks you explicitly queued (`Manual`).
- **`Endless`:** Automatically appended continuation tracks with reason chips (`Similar vibe`, `Related artist`, `Same mood`, `Harmonic flow`, `Smooth tempo flow`, `Forgotten gem`, `From your favorites`), an ON/OFF toggle, a 3-way feel switcher (`Tight`, `Balanced`, `Adventurous`), and a **Refresh** button.

Dragging or moving an Endless track upward into `Up Next` promotes it to a manual queue item. Skipping a track early steers upcoming picks away from its sound neighborhood and artist. All **Start Radio** buttons (track menus, album/artist headers, `R`, and Command Palette) use the unified engine (`POST /api/radio/start`). See [Endless](endless.md) for full details.

### Soulbeet Connect

Soulbeet Connect provides live multi-device presence and playback handoff over WebSocket (`WS /api/ws/connect?device_id=<id>&name=<name>&platform=<platform>`). Each signed-in Web, Desktop, or Android client announces its device and publishes `PlaybackSnapshot` updates so you can transfer the active track, queue (`Up Next` and `Endless` provenance), Endless state, and playback position between devices from the Connect picker in the player bar. Connect 2.0 remote control also supports `SetEndless` to toggle Endless mode on a remote device.

On Android, reopening the app brings back the phone's queue and your place in the song. If Android stopped the player, the queue comes back paused. The phone automatically controls another device only when its own queue is empty and the other device is playing.

- Choose **Control** to use your phone as a remote. Your phone's queue stays in place. When you have a song or queue to send, **Transfer** appears beside **Control** or just below it if space is tight.
- Tap the phone's name or **Use local** to return to that queue. The other player keeps playing until you start playback on your phone.
- **Play here** and **Play on this phone** bring the active device's queue to your phone, replacing the phone's queue. **Transfer** sends the current queue to another device.

### 1-Tap Acquire & Play and On-Keep Archival Upgrade

From Studio Search, clicking play on a track you do not yet own runs the 1-tap Acquire & Play flow:

1. Soulbeet checks your Navidrome library first. If the track is already owned, playback starts immediately with zero downloads.
2. Otherwise Soulbeet searches enabled backends, prioritizing fast `Delivery::LossyOnly` sources when enabled and falling back to archival backends (such as Soulseek or Internet Archive).
3. Live stage events (`Acquiring -> Importing -> Indexing -> Ready`) stream over the user WebSocket, and playback starts automatically once Navidrome indexes the file.
4. Lossy fast acquisitions are recorded in `fast_acquisitions` without automatically re-downloading FLAC. If you later **Keep**, **Star**, or **Promote** the track, Soulbeet queues a low-priority background archival FLAC upgrade on an archival backend and replaces the file cleanly while preserving Navidrome identity, ratings, and playlists.

### Multi-Listener Deletion Guard

On shared Navidrome servers, deleting or dropping a library track runs the Multi-Listener Deletion Guard before touching disk. Any track starred, rated above 1 star, or kept in a playlist by another household listener is protected. When a track is protected or cannot be verified safely, the UI opens a guard preview modal explaining which listeners or checks blocked deletion.

## Native Desktop App (Linux, macOS & Windows)

The desktop client (`desktop/`) is a native offline-first studio player built with `dioxus-desktop` and the shared UI components, with custom frameless Midnight Studio window chrome on Linux.

### Architecture & features

- **UI shell:** `dioxus-desktop` window (`1360x860` default, `960x640` minimum) sharing the Midnight Studio components, URL-free instant navigation, and full keyboard shortcuts (`Ctrl+K`, `/`, `?`, `ArrowUp`/`ArrowDown` volume, `Space`, `Q`/`L`/`I`, curation keys) with the web client.
- **Discover Studio & offline Track Sound Profile:** Includes all four Discover modes (**For You**, **Play a Mood**, **Living Mixes**, **Your Sound**) plus **Sound Profile & Similar** (`Sounds Like This` and `Drift From Here`), with automatic offline fallback powered by `client-core`'s synced neighbor graph and local SQLite metadata.
- **In-process `client-core`:** Local SQLite WAL library mirror, FTS5 instant search, delta-synced `track_sonic_neighbors` graph (`GET /api/client/sonic-neighbors`) for offline Endless playback and track similarity, LRU offline audio/cover-art cache, offline curation/scrobble outbox, and Soulbeet Connect WebSocket.
- **Playback** runs on a dedicated libmpv thread with gapless preloading and ReplayGain. For authenticated audio, the desktop client handles requests and seeks and passes the audio to libmpv without setting a global session header.
- **OS media controls (`souvlaki`):** Integrates with Linux MPRIS2 over D-Bus, macOS Now Playing (MediaPlayer framework), and Windows SMTC for hardware media keys, lock screen controls, and desktop notifications.
- **Floating Mini-Player:** Frameless, always-on-top `360x110` secondary window with drag handle, artwork, mono codec badge, transport controls, star toggle, context-aware Discovery Keep / Drop buttons, and a seekable progress rail.
- **macOS menu bar:** An app menu with Mini Player (`Shift+Cmd+M`), Edit (copy and paste), and Quit (`Cmd+Q`), plus a menu bar status item with Play/Pause, Next, Previous, Mini Player, Show Soulbeet, and Quit.

### Browsing albums and listening offline

In Search, click a library album title to see its tracks without changing the queue. The play button on the cover starts playback. Select the artist to explore more releases. Going back restores your search and lets an album download continue.

In **Offline Only** mode, album and artist playback skips missing or incomplete downloads. If a track is missing, reconnect and finish downloading it. The lyrics panel follows the current song when you seek or change position on a connected device.

After you reconnect, **Activity** shows the changes still waiting to sync. While the player waits for your Navidrome sign-in details, it keeps your listening history queued without using up its retries. Turning **Offline Only** back on pauses further submissions.

When Discovery is off for your account, **Discover** explains why **Refresh Discovery** is unavailable. To turn it on, open **Settings → Discovery & Taste** in the web app.

### Sign-in and offline storage

You can connect the desktop player in three ways.

1. **Browser Sign-In (native loopback SSO):** Opens your system browser to your server's OIDC login flow and listens on an ephemeral IPv4 loopback socket (`http://127.0.0.1:<port>/callback`) with S256 PKCE verification and single-use handoff code exchange. Requires **zero** additional redirect URIs in your identity provider (see [sso.md](sso.md#native-browser-sso-and-qr-device-pairing)).
2. **Pairing Code:** Open **Settings > Account & Apps > Link a Device** in a signed-in browser. On desktop, paste the complete pairing link or enter the server address and the eight-character code.
3. **Password:** Sign in with your Soulbeet or Navidrome username and password (or paste a session token).

Desktop saves credentials in its configuration directory with `0600` permissions on Unix. Pin music to keep it on this device. When the cache fills, Soulbeet removes the least recently used unpinned tracks first.

**Shared computers.** Use a separate operating system account for each listener. Desktop keeps pending offline changes in its local database after sign-out. Reconnect and let changes finish syncing before switching accounts.

### System dependencies (Linux development)

Running `cargo run -p desktop` locally during development requires development headers for `libmpv`, `libxdo`, WebKitGTK 4.1, GTK 3, D-Bus, and OpenSSL:

- **Debian / Ubuntu:** `libmpv-dev libxdo-dev libwebkit2gtk-4.1-dev libgtk-3-dev libdbus-1-dev libssl-dev`
- **Fedora:** `mpv-libs-devel libxdo-devel webkit2gtk4.1-devel gtk3-devel dbus-devel openssl-devel`
- **Arch Linux:** `mpv xdotool webkit2gtk-4.1 gtk3 dbus openssl`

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

On macOS, [build Soulbeet.app from source](development.md#building-the-macos-app) with Homebrew mpv. There is no prebuilt macOS release. After setup, use **Show Soulbeet** in the menu bar to bring back a hidden window.

Prebuilt Linux AppImage (`soulbeet-<tag>-linux-x86_64.AppImage`), Linux Flatpak bundle (`soulbeet-<tag>-linux-x86_64.flatpak`), Android APK, and Windows (`soulbeet-<tag>-windows-x86_64.zip`, bundled with `libmpv-2.dll`) binaries are attached to every GitHub Release alongside `SHA256SUMS.txt`.

- **Linux AppImage:** Fully self-contained (bundles audio-only `libmpv.so.2`, `libxdo.so.3`, GTK 3, and WebKitGTK 4.1; built against `glibc 2.35` for Ubuntu 22.04+, Debian 12+, Fedora GNOME/KDE, and Arch).
- **Linux Flatpak:** `flatpak install --user soulbeet-<tag>-linux-x86_64.flatpak` (sandboxed GNOME 50 runtime with native portal and Wayland/Mesa integration).

## Android & Android Auto

The Android client (`android/`, `minSdk = 26`, `targetSdk = 36`) is a multi-module Gradle project wrapping the same Rust `client-core` engine.

The Android mini-player and the tabs share a panel that takes its color from the cover. On short landscape screens they sit side by side so you can still browse your library while controlling another player. The mini-player and Now Playing show the same device name and icon. The icon turns mint during playback. Tap the name to switch players. Pausing keeps the song and your place visible. When this phone has no song loaded, only the tabs remain. When you control another player, its name stays visible even when idle.

Swipe left across the song to skip ahead or right to go back. The whole row lights up as you swipe. Lift your finger to finish the gesture. Tap the cover or title to open Now Playing. With a mouse, each button lights up on its own when you point to it.

Tap the line below the title to jump within a song. Drag to see the elapsed time and song length, then lift your finger to seek. The progress bar in Now Playing works the same way.

Now Playing keeps Previous, Play or Pause, and Next on screen. On square phones the cover sits beside the song title. In landscape the controls sit to the right of the cover. On short screens or with larger text, swipe up on the song details to reach anything below them, including the volume when controlling another player.

Downloaded songs seek on the phone. For streamed songs, Android reuses buffered audio and can request missing ranges from a completed Navidrome conversion. The player shares 12 MiB of memory across recent streams, up to 6 MiB each, so seeking can also reuse the start of upcoming songs. This temporary buffer does not save songs for offline listening.

On first play, Navidrome can send audio before it knows the byte length. Android can seek within retained Opus audio when it knows the song length. It can also seek locally after receiving a complete response that fits in memory. For positions it cannot reach locally, the player may ask Navidrome to start at the selected second (`timeOffset`). The progress bar keeps the full song length. A seekable response that starts partway through the song can handle later positions directly. Moving earlier than its start requires another source.

### Architecture

- **`:core-bindings`:** Cross-compiled `libclient_core.so` JNI libraries (`arm64-v8a`, `armeabi-v7a`, `x86_64`) and generated UniFFI Kotlin bindings (`org.soulbeet.core`).
- **`:android-media`:** Media3 ExoPlayer playback service (`SoulbeetMediaLibraryService`) with ReplayGain loudness normalization (`Track`, `Album`, `Auto` with album-context detection, or `Off`, plus preamp dB), `NetworkQualityMonitor` (Smart Auto quality switching), `SleepTimerController` (service-hosted timer with smooth fade-out and `End of Track` mode), `NotificationCustomLayout` (context-aware lockscreen controls), Android Auto browse tree (`AutoBrowseTree`) and custom actions (`AutoCustomActions`), background sync worker (`OfflineSyncWorker`), scrobble tracking (`ScrobbleTracker`), local cover art provider (`CoverArtContentProvider`), and cache-aware streaming (`SoulbeetDataSourceFactory`).
- **`:app`:** Jetpack Compose phone UI (`Home`, `Discover` with `For You` / `Play a Mood` / `Living Mixes` / `Your Sound`, `Search`, `Library`, `NowPlayingSheet`, `TrackSoundSheet`, `ShareCaptureSheet`, `SleepTimerSheet`, `QrScannerSheet`, `OnboardingScreen`, `SettingsSheet`) and 4x2 Jetpack Glance Home Screen widget (`SoulbeetGlanceWidget`).

### Zero-friction sign-in & OS Share-Sheet capture

- **3-second QR Device Pairing:** Open **Settings > Account & Apps > Link a Device** on your browser and scan the QR code from Android Onboarding using the built-in FOSS **CameraX + ZXing** scanner (no Google Play Services required), or enter the short pairing code manually.
- **Native Browser SSO:** Tap **Sign in with Browser** to authenticate via Chrome Custom Tabs and return straight to `soulbeet://auth/callback` with a single-use PKCE handoff code. Requires zero extra redirect URIs in your OIDC provider (see [sso.md](sso.md#native-browser-sso-and-qr-device-pairing)).
- **OS Share-Sheet capture (`ACTION_SEND`):** Share any track, album, or playlist link from Spotify, YouTube Music, Deezer, or ListenBrainz directly to Soulbeet from Android's system share sheet. Owned tracks play or queue immediately; missing music can be added to your library in one tap.
- **Share Notifications (no FCM):** Household track and album shares trigger clickable Android notifications fetched directly from your own Soulbeet server via the live WebSocket connection plus a periodic 15-minute Android WorkManager background poll, with zero dependency on Google Firebase Cloud Messaging (FCM). Toggle them under **Settings > Share Notifications**. Tapping a notification opens `soulbeet://share/<batch_id>` into the non-hijacking **"Shared With You"** preview (`Play Now`, `Play Next`, `Add to Queue`, `Open Album`) so current playback is never interrupted, or `soulbeet://notifications` for the full notifications inbox.

### Mobile listening ergonomics & Discover studio

- **Discover studio modes:** Switch between **For You**, **Play a Mood**, **Living Mixes**, and **Your Sound** right from Discover, and open `TrackSoundSheet` (**Sound Profile & Similar**) on any track for human-readable energy/pace/mood traits, **Sounds Like This**, and **Drift From Here** (works both online and offline via `client-core` fallback).
- **Rich `TrackRow` actions:** Every track menu offers `Play Next`, `Add to Queue`, `Start Radio`, `Sound Profile & Similar`, `Go to Album`, and `Go to Artist`.
- **Album-grouped Artist Detail & Shuffle:** Artist views group releases into clickable albums alongside top tracks and one-tap **Shuffle**.
- **Service-hosted Sleep Timer:** Set a countdown or **End of Track** from Now Playing; `SleepTimerController` runs inside the media service with a gentle volume fade-out before pausing so it stays accurate even when the screen is off.
- **Lockscreen & Quick Settings media controls:** Context-aware 2-slot notification actions adapt automatically: pending Discovery tracks show **Keep** and **Drop**, while permanent library tracks show **Star / Unstar** plus your configured secondary action (**1★ & Skip** or **Track Radio**).
- **4x2 Glance Home Screen Widget:** Control playback, view current track artwork and metadata, and jump straight into Now Playing from your launcher.

### Smart Auto quality, offline sync, and credential storage

- **Smart Auto audio quality (default):** `NetworkQualityMonitor` automatically switches between **Lossless FLAC** on unmetered Wi-Fi and **Opus 160 kbps** (`CellularOpus160`) on metered cellular networks without polling. Users can also lock playback to Lossless FLAC or Opus 160 kbps in Settings.
- **Offline cache & Auto-Pin controls:** Defaults to a **4 GB audio cache quota** (plus 256 MB cover art cache) with LRU eviction for unpinned tracks. Toggle Wi-Fi-only auto-caching and individual Auto-Pin rules (**Drive Mix**, **Starred**, **Weekly Radar**, **Active Seasonal**) directly in Settings.
- **Background sync & Outbox recovery:** `OfflineSyncWorker` (Android WorkManager) drains the offline scrobble/curation outbox, refreshes the local SQLite mirror from Soulbeet and Navidrome, delta-syncs compact top-15 neighbor edges into `track_sonic_neighbors` (`GET /api/client/sonic-neighbors?since_version=<v>`) for offline Endless and Track Sound fallback, and runs Wi-Fi auto-cache rules. Any dead-lettered outbox mutations can be retried in one tap with **Retry Failed** in Settings.
- **Encrypted credentials:** Session secrets (`auth_token`, `subsonic_token`, `subsonic_salt`) are encrypted with an Android Keystore AES-256-GCM key (`SecretCipher`) before being stored in DataStore Preferences.

### Android Auto

Android Auto exposes a 4-tab media browser (`For You`, `Playlists`, `Library`, `Radio`) backed entirely by local SQLite queries in `client-core` so browsing works with zero network latency and continues working offline:

- **For You:** Pending Discovery triage shortcut, active Moment Mixes, and Seasonal Packs.
- **Playlists:** Synced Navidrome playlists.
- **Library:** Offline tracks, Recent albums, and A-Z artist buckets (`A-D`, `E-H`, `I-L`, `M-P`, `Q-T`, `U-Z / #`).
- **Radio:** Quick-launch unified Start Radio stations powered by the online server engine or synced local neighbor graph and SQLite metadata when offline.

Voice search resolves against the local FTS5 index, and the last playback session is persisted in SQLite for automatic resumption on car ignition. `SoulbeetMediaLibraryService` runs **headless Endless continuation** directly inside the media service (no phone UI required), querying `/api/endless/next` with a 1.5-second timeout and seamlessly falling back to the local `track_sonic_neighbors` table or local metadata when offline.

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

- Prerelease tags (such as `v1.0.0-alpha-1`, `v1.0.0-beta-0`, or `v1.0.0-rc-1`) automatically upload to the `alpha` (closed testing) track while Google Play gates Open Testing behind the 12-tester closed-testing requirement, and stable tags (`v1.0.0`) default to `beta`.
- Manual `workflow_dispatch` runs accept `play_track` (`auto`, `internal`, `alpha`, `alpha,beta`, `beta`, `production`, `skip`) and `play_status` (`completed` or `draft`). Once Open Testing unlocks in Play Console, `play_track=alpha,beta` can publish to both closed and open testing together. While the app is still in Play Console's initial Draft state before first review approval, either dispatch with `play_status=draft` or set repository variable `GOOGLE_PLAY_DEFAULT_STATUS=draft`.
- Note that Google Play requires uploading the very first signed `.aab` manually in Play Console to enroll the app in Play App Signing before API uploads succeed.
