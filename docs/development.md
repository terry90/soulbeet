# Development

To start Soulbeet locally, [run the server and web UI](#running-the-server-and-web-ui-from-source) or use the [seeded local build](#seeded-local-dev-build) with sample data. The sections below cover tests, native clients and screenshots.

## Choosing checks

Start with the tests closest to the change, then cover the clients and services that use it. Run these commands from the repository root. See the [test workflow](../.github/workflows/test.yml) for dependencies and lint commands.

| Change | Check |
| --- | --- |
| Server and shared libraries | `cargo test --workspace --exclude desktop --features server,dioxus/server --lib --locked` |
| Web routes in the server binary | `cargo test -p web --features server,dioxus/server --bins --locked` |
| Browser build | `cargo clippy -p web --target wasm32-unknown-unknown --no-default-features --features web --locked -- -D warnings` |
| Providers and discovery | `cargo test -p soulbeet --lib --locked` |
| Native client core | `cargo test -p client-core --locked` |
| Desktop | `cargo test -p desktop --locked` |
| Android | Regenerate [Rust bindings](../android/core-bindings/README.md) with `./scripts/build-android-core.sh`, then run `(cd android && ./gradlew :android-media:testDebugUnitTest :app:testDebugUnitTest)` |
| iPhone | On an Apple silicon Mac, run `ios/scripts/build-core.sh` and `ios/scripts/test.sh`. See [iPhone setup](../ios/README.md#build-from-source). |
| Python helpers | `python -m pytest -q lib/soulbeet/tests/probe lib/soulbeet/tests/import lib/soulbeet/tests/sonic` with Python 3.11+, beets, numpy and pytest |

For changes to Android seeking, buffering or stream reuse, run the [seek checks](#verifying-android-seeks). For Android player UI changes, [check the layout](#checking-the-android-player-layout) on the candidate build.

### Checking Android release builds

R8 runs on release builds. After generating the Rust bindings, run `(cd android && ./gradlew :app:bundleRelease)` and `python3 scripts/check_android_bundle.py android/app/build/outputs/bundle/release/app-release.aab`. The check reads the mapping embedded in the bundle. It verifies that R8 renamed app and media classes and kept the names used by the native bridge, widgets and background work.

When changing keep rules, install a signed release over the previous build. Reopen the app with a saved queue, check the widget and background sync, and confirm the native core opens the library. To decode a crash outside Google Play, use the mapping from that exact build, available in the bundle at `BUNDLE-METADATA/com.android.tools.build.obfuscation/proguard.map`.

### Verifying queue and playlist confirmations

On Android, web and desktop, add a track to the queue and immediately open **Add to Playlist**. Check that the first message clears, only one confirmation appears after saving, and the last row stays reachable. Try two actions in quick succession. Check that the second message replaces the first and gets its own timeout. Taps and clicks should reach the controls underneath. Try the same flow with a shared song and while controlling another device.

Web and desktop share `ui::FloatingNotice`. Use the player’s enqueue methods for listener actions. The player supplies feedback once, so menus should just dispatch the action. Connect replays dispatch silently. For a native dialog, check that only its live region announces the message. Keep actions such as Undo accessible separately.

### Testing native HTTPS

The shared Rust HTTP and WebSocket clients use rustls with AWS-LC. Android uses bundled Conscrypt for OkHttp and keeps the platform trust manager. Run `cargo test --locked -p client-core --test tls` and `(cd android && ./gradlew :android-media:testDebugUnitTest --tests '*SoulbeetHttpTest' --tests '*SameOriginHttpDataSourceTest')`. The loopback servers test TLS 1.3 with only `X25519MLKEM768`, conventional TLS 1.3, TLS 1.2 and rejection of an untrusted certificate.

For a device check, use a test server with a trusted certificate. Check the negotiated group in the proxy log for sign-in, library refresh, artwork, direct and proxied streams, and a Connect reconnect. Seek on both streams, reopen with the saved account and repeat on a conventional HTTPS server. Keep request bodies, cookies and signed URLs out of the logs.

### Testing bundled setup

Run [the fresh-install check](../e2e/tests/fresh-stack.ts) on a Linux host with Docker Engine, Compose 2.24.4 or newer, Node.js 22 and FFmpeg. The host needs to reach Docker bridge addresses directly. From the repository root, build the test image and run the standalone browser check.

```bash
docker build --build-arg TIER=full -t soulbeet:e2e .
cd e2e
npm ci
npm run fixtures
npx playwright install --with-deps chromium
npx tsx tests/fresh-stack.ts
npx tsx tests/fresh-stack.ts --archive
```

Each run starts a separate copy of the production stack with empty data directories, no `.env` and no published ports. Both use the Full image, the bundled Navidrome and slskd services, and generated test tones. The browser checks that the playback clock advances on a decoded stream.

The first run tries an occupied folder, creates the owner, resumes setup, starts locally, recovers from a rejected Soulseek nickname, imports a song and checks exactly what slskd can share. It restarts the stack, signs in again, plays the song, revokes sharing and changes the password. A local login fixture keeps credentials and music off the public network.

The second run chooses Internet Archive, searches from Home, downloads an album and waits for indexing before playing it. The isolated catalog serves the generated recordings and metadata. The test overlay disables automatic lyrics, cover and genre lookups that would require public services.

### Testing upgrades

Keep committed SQL files in `api/migrations/` and `lib/client-core/migrations/` unchanged. SQLx checks the entire file, including comments. Give each new migration a version higher than the last one in its directory. A preview APK can already have applied a migration before a release is tagged.

If a checksum differs, identify the build that applied the migration, restore the original file and test again with the old history intact. Only discard databases you created as disposable test fixtures.

Run `bash scripts/check-upgrades.sh` from a checkout with release tags. To check a specific earlier build as well, pass its commit or tag, for example `bash scripts/check-upgrades.sh v1.0.0-beta-1`. The script reads the earlier SQL from Git, creates populated temporary databases, runs the current server and client startup migrations, then reopens both databases and verifies the saved data. CI also checks the pull request base or previous main branch revision.

For changes to stored data, add a test that writes the old format and reads it through the current application. Include affected preferences, caches, queues, offline downloads and credentials. Check the data and the behavior that uses it after an in-place upgrade and a second restart. Test a fresh install separately.

On Android, install the new APK over a populated earlier build on an emulator without clearing storage. Check Library, playback state and refresh after restart.

### Verifying listener settings

Use authenticated `GET /api/settings` to read account choices. Send only changed fields in the `update` object of `POST /api/settings`. A change to `lrclib_word_timing` needs `expected_user_id` from the last confirmed settings. A change to `scrobble_discovery_previews` needs both `expected_user_id` and `expected_scrobble_discovery_generation` from the last confirmed state. Reload stale values before asking the listener to decide again. Missing consent fields on older servers grant no permission.

The player sends qualifying previews to Soulbeet even with direct streaming. The server claims each account and play ID before sending to Navidrome. It does not retry an uncertain submission after the claim. A raw Subsonic client using the proxy has no play ID or consent version. The proxy checks current permission for permanent reports and suppresses live preview announcements.

- Compare a fresh account with an upgraded one that has no settings row and one with custom mixes and one-star deletion enabled. Check the [expected defaults](configuration.md#settings-in-the-web-ui). Opening a section or following a link should cause no preference writes. Change music variety on one device and queue timing on another, then reload both.
- Open **Settings > Discovery** on web, desktop, Android and iPhone. Change the name, size and review period of one mix. Check that the other players pick up the changes and that inactive mixes retain their settings. Verify a stale edit cannot overwrite another player’s changes.
- On Android, select an explicit language and then return to **Auto (System)**. Check after restart, offline, after reconnecting and with an older server that omits language support. Changing the system language should now change the app language.
- Use a synthetic song with line times and count requests to a local LRCLIB fixture. Open lyrics on two players. With **Settings > My Library > Lyrics > Look up word timing** off, expect no external requests. Enable it on one player, refresh lyrics on both and check that they share a lookup. Turn it off again and refresh. The next view should show only local timing even with a warm cache. Compare a native word-timed song and a song with no lyrics.
- For [preview history](clients.md#discovery-previews-in-listening-history), use a disposable library. Compare direct and proxied streaming. Count requests to `POST /api/client/discovery-play`, upstream submissions and actual Navidrome play counts. A successful response alone does not establish that the listen was recorded. Check short skips, Keep during playback, Drop before sync, handoff and a genuine replay. Expect no preview Now Playing submissions.
- With a preview queued offline, turn history off and on from another device. Reconnect twice. The old play must stay unsent and a simultaneous favorite or rating must sync. Check `pending_discovery_plays` separately from `mutation_outbox`. Repeat with a different login and an older server.
- On Android, try metered Wi-Fi and a full audio cache. Attempt to lower the limit below the size of manual downloads. Verify the app rejects the reduction and leaves the previous limit in place. Upgrade a device already over budget and check that downloads pause while saved songs remain playable. Include a shared folder containing an unrelated file.

### Checking illustrated mix covers

The JPEGs in `ui/assets/sleeves/drawable-nodpi` and the matching JSON files in `ui/assets/sleeve_motion` are shared across clients. Draw the layers in order on a 600 × 400 canvas, with the same centered crop as the image. Each key holds `[phase, x, y, radiusX, radiusY, degrees, opacity]`. Interpolate linearly between keys at `(elapsed / seconds + offset) % 1`. Angles run clockwise. Arcs use `start` and `sweep` in degrees and a stroke `width` in artwork pixels. All layers repeat together after 12 seconds.

Follow a mix from Home and Discover to Living Mixes, the library and the playlist header. Verify that Deep Cuts (`adventurous`), Drive (`drive_mix`), Focus (`deep_focus` and `focus_flow`) and `mix.taste_island.core.1` through `.6` keep their artwork. Check the Android TV card during playback and compare the static Android Auto tile with the center of the phone cover. Duplicate a built-in mix and change its color. Only the copy should change.

Check the narrow card, square cover and wide header. Play one mood and select another. The first card should keep moving and the second should get the selection border. Pause and move the pointer and keyboard focus away. The image should match its resting state. Switch on reduced motion while a card is playing and check again. In the browser, `window.__soulbeetMixAnim.stats()` reports the number of running canvases.

### Verifying shared playback controls

Use three test accounts on the same server. Give the owner and member different libraries and a player with the same name on each account. Leave the third account without access.

1. Check that [sharing controls](clients.md#share-controls-with-another-member) starts off after an upgrade and on a fresh install. Share one player with the member. Check access again after restarting the server. The third account should see no shared player.
2. With both accounts playing, use **Shared with you** to pause, resume, seek, skip and adjust volume where supported. Verify the owner’s player responds once and the member’s music keeps playing. Check that the member makes no requests for the owner’s audio or artwork and that the shared song stays out of the member’s listening history, widget and lock screen.
3. Start a seek, then move playback on the owner’s account. Release the slider and verify that neither player seeks. Repeat while removing access. Reconnect both players and check that no command repeats. Remove access with the player offline and verify it stays private when it returns.
4. Close **Devices**. Check that requests for shared players stop and that ordinary transfers and remote controls still work between devices on the same account.

## Music catalog

The [music catalog](music-catalog.md) is a SQLite file that `tools/catalog-builder` makes from the MusicBrainz export `mbdump.tar.bz2`. Its tables are described in `lib/soulbeet/src/local_catalog/schema.rs`, and the parts and manifest that servers download in `manifest.rs` next to it.

### Building one

The build needs Python 3, GnuPG, tar, bzip2, jq, about 25 GB of free disk and 11 GB of memory. Run it on a disk, not on a `/tmp` that is held in memory.

```bash
name=$(curl -fsS https://data.metabrainz.org/pub/musicbrainz/data/fullexport/LATEST)
python3 scripts/catalog/fetch_export.py "$name" export TIMESTAMP SCHEMA_SEQUENCE \
  $(cd tools/catalog-builder/fixtures && ls -d mbdump/*)

cargo run --release -p catalog-builder -- --export export --out catalog.db \
  --generation "$name-1" --report --remove-export > report.json
CATALOG="$PWD/catalog.db" cargo test --release -p soulbeet --test live_search_benchmark \
  -- --ignored --nocapture catalog_on_disk

cargo run --release -p catalog-builder -- pack --file catalog.db --out pack \
  --generation "$name-1" --source-date "$(jq -r .meta.source_date report.json)"
CATALOG_SIGNING_KEY=$(cat catalog.key) \
  cargo run --release -p catalog-builder -- sign --manifest pack/manifest.json
```

`fetch_export.py` checks the export against the list of checksums that MetaBrainz signed and unpacks only the tables the builder reads, without keeping the archive. The server sends about 1 MB/s, so this takes about two hours.

A generation is the name of the export and a number that rises with each build of it. `--listeners <file>` adds listener counts, one MusicBrainz ID, a tab and a number per line. [Hosting your own](music-catalog.md#hosting-your-own) explains the key and how to serve the folder `pack`.

With `--additions-to <manifest.json>`, for the build and for `pack`, only the albums are written that are newer than the full catalog of that manifest. `pack` then lists both in one manifest. This needs the manifest alone, not the full catalog, and the export must be later than the one of the full catalog. The sample searches expect older albums and do not fit such a file. `scripts/catalog/new_albums.sh <file>` prints its best known recent albums instead.

### Publishing

[Publishing the music catalog](publishing-music-catalog.md) tells the person who approves what to check and where to click. This is how it works.

The **Music catalog** workflow (`.github/workflows/catalog.yml`) starts by itself every month, and by hand from `master`. It builds a full catalog in January, April, July and October, or when none is published, and additions to the published one in the other months. By hand you can choose either. For additions it reads the published manifest and checks its signature against `scripts/catalog/public-keys`. It builds, checks and packs the catalog and keeps it as an artifact for 30 days. A run of the timer, or one with **publish** on, then waits for approval in the `music-catalog` environment. After that it signs the manifest with openssl and uploads to the release of the layout, `catalog-1`. GitHub ends a run that nobody approved after 30 days. A publication replaces the manifest as a whole. One with additions leaves the full catalog in it unchanged, and is refused when another full catalog or newer additions were published while it waited. The release holds the published catalog and additions, and those before them. In a fork the timer does nothing.

Before the first publication:

1. Create the environment `music-catalog` with a required reviewer, limited to `master`. If it is there already, check that it has the reviewer: GitHub creates a missing one without any protection as soon as a run needs it. Leave **Prevent self-review** off, since the owner approves runs that the owner started. The workflow publishes nothing while no reviewer is set.
2. Make two key pairs with `catalog-builder keygen --out <file>`: the one to use and a spare.
3. Add both public keys to `scripts/catalog/public-keys`, in base64, and to `TRUSTED_KEYS` in `lib/soulbeet/src/local_catalog/manifest.rs`, as bytes, the one in use first. A test keeps the two the same, and the workflow does not publish with fewer than two. Servers accept the catalog from the release that contains the keys.
4. Add the private key in use to the environment as the secret `CATALOG_SIGNING_KEY`, not to the repository. Keep the private half of the spare offline, not on GitHub.

If the key in use is lost, put the private half of the spare in the secret. Servers accept it without an update. If somebody else has the key, also remove it from both lists and release. If they published a catalog with it, list that one as withdrawn too, since servers that installed it take only newer ones. Add a new spare in either case.

To withdraw a published catalog:

1. Add its generation, or that of the additions alone, to `scripts/catalog/withdrawn` on `master`, and leave it there.
2. Run the workflow with **withdraw** on and approve it. It builds nothing. It signs the published manifest again with the list and a higher number. A run that still waits for approval does not hold it up.
3. Build a corrected catalog. Every publication includes the list as it is on `master` at that moment.

Raise `SCHEMA_VERSION` in `lib/soulbeet/src/local_catalog/schema.rs` with every change that an older reader cannot read, also one of `FORMAT` in `manifest.rs`. The server's address and the release both follow it. Keep the reader able to read the layout before, since servers have that one installed when they update Soulbeet. A withdrawal reaches the release of one layout: for a catalog of an older one, give its number as **layout**. Entries that are new in the manifest are ignored by older servers and need no new layout.

After changing the builder, the packing or these scripts, run `cargo test --locked -p catalog-builder` and `python3 -m unittest scripts/catalog/test_publishing.py`.

## Running the server and web UI from source

1. Install Rust, the Dioxus CLI (`dioxus-cli`), Node.js and npm.
2. When adding, changing or removing Tailwind classes in `web/src/`, `ui/src/` or `desktop/src/`, or editing `web/assets/input.css`, regenerate and commit `web/assets/tailwind.css` **before testing, taking screenshots or opening a PR**. CI checks the generated file with `git diff --exit-code web/assets/tailwind.css`.
   ```bash
   npm ci && npx @tailwindcss/cli -i ./web/assets/input.css -o ./web/assets/tailwind.css
   ```
   For live development, run the watcher in a separate terminal:
   ```bash
   ./css.sh
   ```
3. Run the app:
   ```bash
   dx serve --platform web
   ```

### Local Sonic analysis development overrides

When running the server outside the `:full` container, point Soulbeet at a local Sonic checkout/venv and model using environment overrides:

```bash
export SOULBEET_SONIC_DIR=/path/to/local/sonic
export SOULBEET_SONIC_MODEL=/path/to/discogs-effnet-bsdynamic-1.onnx
export SOULBEET_PYTHON_BIN=/usr/bin/python3
export SOULBEET_FFMPEG_BIN=/usr/bin/ffmpeg
export SOULBEET_SONIC_WORKERS=1
```

`SOULBEET_SONIC_DIR` should contain `worker.py` (from `build/sonic/worker.py`), `lib/python3.x/site-packages` (with `onnxruntime` and `numpy` installed from `build/requirements-sonic.txt`), and `models/discogs-effnet-bsdynamic-1.onnx` (or override the model file directly with `SOULBEET_SONIC_MODEL`). Set `SOULBEET_PYTHON_BIN` if you want to point Soulbeet at a specific Python 3.11+ interpreter instead of `python3` on `PATH`. Run the Sonic worker Python tests directly with:

```bash
python -m pytest -q lib/soulbeet/tests/sonic
```

### Building and running with Docker from source

The root `compose.yaml` runs prebuilt images for production. To build and run Soulbeet from your local source checkout with Docker Compose, use `docker-compose.dev.yml`:

```bash
docker compose -f docker-compose.dev.yml up --build
```

### Published image builds

The image workflow builds the server once per architecture. The tier builds use the same commit, build ID and `SOURCE_DATE_EPOCH=0` so they can reuse the server cache. The end-to-end build shares the epoch because Docker includes it in the cache key for `WORKDIR`. On GitHub the browser tests run side by side in several legs, and those that change the whole instance have a leg of their own; `npx playwright test` in `e2e/` still runs all of them.

The published images use the Unix epoch for the image creation time and rewritten file timestamps. Docker may show a creation date in 1970. Check the `org.opencontainers.image.created` and `org.opencontainers.image.revision` labels for the build time and source commit. The Dockerfile keeps the epoch out of the installation commands and precompiles Python bytecode with hashes so it remains valid after export.

A release can reuse successful tests from the master push for the exact commit. Both server builds and all six image smoke tests must still pass before promotion. The medium and full images fingerprint a silent FLAC through pyacoustid on both architectures.

## Seeded local dev build

To review UI and UX changes interactively in desktop and mobile browsers without touching real data or external services, run the one-command seeded dev stack (debug binary on port `9766` with passwordless `admin` auto-login, mock Navidrome with SVG covers and playable demo audio, local service stubs, and an isolated SQLite DB under `.runtime-dev/`):

```bash
./scripts/dev-seeded.sh up --local-only          # Bind only to 127.0.0.1
./scripts/dev-seeded.sh up --local-only --build  # Rebuild after code changes
./scripts/dev-seeded.sh up                       # Allow access from a trusted LAN
./scripts/dev-seeded.sh reset --all-mixes        # Reset demo data and show every built-in mix sleeve
./scripts/dev-seeded.sh down                     # Stop all dev stack daemons
```

By default it binds `0.0.0.0:9766` (trusted LAN only) so you can open `http://127.0.0.1:9766` on your workstation or `http://<workstation-ip>:9766` on your phone. Auto-login (`SOULBEET_DEV_AUTOLOGIN=1`) is compiled only in debug builds and omitted from release binaries.

## Native desktop app (`desktop/`)

On Linux, install the development packages needed for `cargo run -p desktop`:

- **Debian / Ubuntu**: `libmpv-dev libxdo-dev libwebkit2gtk-4.1-dev libgtk-3-dev libdbus-1-dev libssl-dev`
- **Fedora**: `mpv-libs-devel libxdo-devel webkit2gtk4.1-devel gtk3-devel dbus-devel openssl-devel`
- **Arch Linux**: `mpv xdotool webkit2gtk-4.1 gtk3 dbus openssl`

Run and test from the repository root:

```bash
cargo test -p desktop
cargo run -p desktop
```

On Linux, run `xvfb-run -a bash desktop/packaging/test-linux-media-controls.sh` with Xvfb, xauth, xdotool, dbus-run-session and gdbus installed. The test starts the app with its own session bus and empty profile, withholds animation frames and checks that the main window opens and two MPRIS volume changes reach the player.

To check playback on Wayland, play a song, switch to another workspace and wait a few seconds. Pause, resume and skip with the media keys. Each action should take effect while the player is still hidden. Return to the player and check that the song and playback state stay the same. Use a compositor that stops sending frames to hidden windows, such as niri 26.12 with its default window rules.

Build a self-contained Linux AppImage (bundles audio-only `libmpv.so.2`, `libxdo.so.3`, GTK 3, and WebKitGTK 4.1 via `linuxdeploy` + `linuxdeploy-plugin-gtk.sh`):

```bash
./desktop/packaging/build-linux-appimage.sh
```

Build a self-contained single-file Linux Flatpak bundle (includes WebKitGTK 4.1 via `org.gnome.Platform//50` plus bundled audio-only `libmpv.so.2` and `libxdo.so.3`):

```bash
./desktop/packaging/build-linux-flatpak.sh
```

### Building the macOS app

Install mpv with Homebrew, then build the desktop executable and the app bundle from the repository root.

```bash
brew install mpv
export MACOSX_DEPLOYMENT_TARGET=12.0
export LIBRARY_PATH="$(brew --prefix mpv)/lib"
cargo build -p desktop --release --locked
./desktop/packaging/macos/build-app-bundle.sh   # writes target/Soulbeet.app, or set OUTPUT_PATH
```

The app targets the build machine’s architecture and links to Homebrew’s `libmpv`. The bundle has an ad hoc signature and is built locally. The script verifies the staged bundle before replacing an existing copy. If you set `OUTPUT_PATH`, choose a path ending in `.app`. The script rejects symlinks and apps with a different bundle identifier.

To run the checks on GitHub, open **Actions > Tests > Run workflow** and select **Run macOS desktop checks**. To run the bundle check locally, use a graphical macOS session and the environment above. The test builds a temporary bundle, checks what happens if signing fails, launches the app and verifies that Hide leaves it running and Quit closes it.

```bash
cargo build -p desktop --release --features macos-smoke --locked
bash desktop/packaging/macos/test-app-bundle.sh
```

The `macos-smoke` feature lets the test request Hide after the window appears. Run the ordinary release build again before packaging a copy for everyday use.

## iPhone (`ios/`)

Follow the [build instructions](../ios/README.md#build-from-source) to generate the Swift bindings and Xcode project. The app reads fonts from `android/app/src/main/res/font/`, font licenses from `web/assets/fonts/` and test cases from `lib/shared/tests/`. Change these in their original locations.

On GitHub, choose **Actions > Tests > Run workflow > Run iPhone simulator tests and build an unsigned IPA**. The check runs on demand and needs no signing credentials. It does not publish a build.

Before distribution, test password sign-in, pairing and browser sign-in against a disposable server. Play a song, save an album, restart offline and play a saved track. Reconnect and verify that a favorite syncs only once. Check lock screen controls, interruptions and device transfers on a real phone. See [iPhone distribution](../ios/README.md#distribution).

## Android and Android Auto (`android/`)

Prerequisites: `cargo-ndk` (`cargo install cargo-ndk`), Rust Android targets (`aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android`), Android NDK (auto-discovered from `ANDROID_NDK_HOME` or `~/Android/Sdk/ndk/`), and Android SDK (API 36).

1. Cross-compile `lib/client-core` into JNI `.so` libraries and regenerate UniFFI Kotlin bindings (`android/core-bindings/`). Re-run this step whenever `lib/client-core/src/ffi.rs` or exported FFI models change:
   ```bash
   ./scripts/build-android-core.sh
   ```
   Pass `--profile debug --abis "arm64-v8a"` for faster local builds.
2. Run unit tests and assemble the debug APK:
   ```bash
   cd android
   ./gradlew testDebugUnitTest :app:assembleDebug
   ```

### Checking Android session renewal

Android uses the existing `POST /api/auth/refresh` endpoint on sign-in or upgrade and in the last week of a 30-day access token. The app supplies a Bearer token and sets `X-Soulbeet-Session` to `renewable`. On enrollment it saves a random secret in encrypted storage before sending it as `X-Soulbeet-Enrollment`. A server that supports renewal confirms registration in `X-Soulbeet-Renewal`. Retrying the same enrollment after an interrupted response is safe.

Later refreshes and sign-out send the matching `X-Soulbeet-Renewal` with the signed access token. Keep these headers out of logs. Ordinary API calls still require an unexpired access token. Renewal keeps the same session ID, so a sign-out revokes all copies on that device. A password change invalidates all prior grants for that user.

Run the Android tests for `SignInViewModelTest`, `SessionRenewalTest` and `AppPreferencesRenewalTest`. Run `cargo test -p api --features server,dioxus/server --test session_renewal_http --locked` to exercise the server routes.

With a test account, upgrade a signed-in device with cached songs and pending changes. Check for one renewal on first connection. Reopen twice and check that a healthy session needs no more requests. On a test server with a short access lifetime, let the phone sleep past expiry. Before opening Lyrics, pull down on Tracks and Home, then tap **Refresh Discover**. Confirm one renewal before queued edits or bootstrap. Check that the active song’s lyrics load without a prompt. Repeat after reconnecting with a Favorite queued in the background. Check that the edit arrives once. Simulate a temporary renewal outage and retry a pull as soon as the server returns. Neither the queue nor the sign-in should be cleared. Record only paths, counts and statuses.

Start again with an already expired session from the previous build. Pull down on Tracks and check that the app offers sign-in without sending expired credentials to bootstrap. Cancel sign-in and verify playback continues. Check that returning to the same account resumes the pull once. Repeat from Lyrics. Repeat, sign in with the same account and check the queue, downloads and lyrics. Try a key or code for a different account and confirm it cannot replace the library. Verify signing out and changing the password both prevent reuse of the old session.

### Checking Android TV

Build the usual APK with the ABI of the test device. For the Android TV x86_64 emulator use `./scripts/build-android-core.sh --profile debug --abis x86_64` before assembling. The phone launcher and the Leanback launcher use the same activity. Check a landscape phone separately to confirm it still shows the phone UI.

1. Upgrade a paired TV in place and reopen it twice. Check the existing account, device name and paused queue. Also try a fresh install from the TV launcher. Use the remote to enter the server address, retry an expired code and pair with a new one.
2. With no second player, play a playlist and a mix. Try Previous, Play or Pause, Next and the remote's media keys. Press Back, confirm the same card has focus, then reopen the player without restarting the song. Check a long row, large text and a long translation.
3. Start playback elsewhere on the same account. Verify that the TV waits for **Play on this TV** and picks up the queue and position. From **Devices**, control the TV, load an individual track and change the queue. Disconnect and reconnect the controller.
4. Leave the app during playback, then while paused. Check that playback continues in the first case and the idle TV drops out of Devices in the second. Reopen, select the device name, cancel sign-out, then confirm sign-out on a disposable account.

### Checking Google Cast on Android

Run the Android media and app tests, the server library tests and the session renewal HTTP test above. The release bundle check verifies that the Cast SDK can find its options provider after shrinking. Use a phone with Google Play services, a Cast receiver and a speaker group for the following checks.

1. With the phone and speakers on the same network, open **Devices > Google Cast** during playback. Pick the group. Confirm that the phone goes silent and the song continues at its current position. Try a paused transfer too. Verify that Soulbeet Connect still lists the other signed-in players.
2. Count requests without logging query strings or cookies. The receiver should fetch audio from Soulbeet, including for a downloaded song. Check seeking and a format that needs conversion. Try a server under a path prefix and a server unreachable from the receiver.
3. Check Now Playing, speaker volume, the lock screen, duplicate queue entries, shuffle, repeat and automatic advance with the screen off. Check Navidrome for one live announcement and one qualifying play. Repeat with a Discovery preview and check that it stays out of normal history.
4. Interrupt Wi-Fi, pause or seek, then reconnect. Stop casting and resume on the phone. Try taking over the receiver from another sender, going offline and signing out. Confirm that no unexpected playback starts. On a device without Play services, check local playback and Soulbeet Connect.

The stream endpoint uses a short-lived ticket scoped to one track and the requesting session. Keep query strings out of proxy logs. The ticket store lives in the server process, so route the phone and receiver to the same instance.

### Verifying Android seeks

The Android CI job runs `SameOriginHttpDataSourceTest` against a loopback HTTP server. The tests count requests and check the returned audio bytes, offsets, session changes and Offline only behavior. Run them from `android/` with `./gradlew :android-media:testDebugUnitTest --tests '*SameOriginHttpDataSourceTest'`.

For a device check, use a test account with queue prefetch downloads disabled and a server that logs the track ID, offset, status, range and bytes sent. Keep tokens and full URLs out of logs. Use a short song that fits in the player buffer followed by a longer one. Record initial requests separately and check both songs after each drag.

| Setup | Action | Expected result |
|---|---|---|
| Downloaded song, last in queue | Seek forward and back while playing and paused | No audio request. Playback stays paused when appropriate. |
| Completed server conversion with the next song already preloaded | Make six seeks inside the buffered part | Reopening the same buffered ranges of either song adds no requests. New audio may load as the buffer advances. |
| Long seekable stream | Jump beyond buffered audio | The player requests missing byte ranges on the same stream. Check the position after playback continues. |
| First Opus conversion with no byte length | With 52 seconds buffered, seek to 9, 15 and 19 seconds, then to 136 seconds | Nearby seeks use retained samples. Only the distant jump needs a fresh offset. |
| Short song followed by an Opus conversion | Seek in the fully received response, let playback advance and seek in the preloaded part of the next song | Both songs keep their own duration. Neither seek restarts a stream. |
| Seekable stream starting partway through a song | Seek within the retained part, then earlier than its start | The first seek uses the relative position. The second can open an earlier stream. Both keep the full duration. |
| Interrupted stream starting at 136 seconds | After seven more seconds, interrupt the connection and let the player retry. Repeat with a new seek while offline. | The retry resumes at 143 seconds or at the newer selection. Restarting the app restores the same position. |
| Automatic quality on mobile data | Switch to Wi-Fi during an Opus conversion, then seek beyond the buffer and try another song. | Offset requests keep the original conversion quality. The next song can use the current Wi-Fi setting. |

Change tracks twice and return twice, then restart the app. Check the queue, playback position and duration after each step. Test the mini-player and Now Playing. Compare request counts after playback has settled as well as immediately after release.

### Checking the Android player layout

On pull requests, the Android test job publishes an **android-player-states** artifact. Open the HTML file to compare the rendered controls, including other devices, playback states, long names, large text and touch feedback. Each image opens at full size. Add each new visual state to `MiniPlayerStatesTest` or `NowPlayingSmallScreenComposeTest` alongside the component change.

To generate the gallery from the repository root with the Android bindings installed, use an empty output folder so old captures cannot enter a new comparison.

```bash
mkdir -p android/app/build
export SOULBEET_SCREENSHOT_DIR="$(mktemp -d "$PWD/android/app/build/player-states.XXXXXXXX")"
(cd android && ./gradlew :app:testDebugUnitTest --rerun --tests '*MiniPlayerStatesTest' --tests '*NowPlayingSmallScreenComposeTest')
python3 scripts/android_ui_gallery.py "$SOULBEET_SCREENSHOT_DIR"
```

Review the initial and scrolled states at full size. Compare the song, artwork, buttons and labels before and after each change. Keep checks for complete control bounds alongside screenshots. A partly visible control can still pass a visibility check.

Check the installed app with system bars visible. Try 400 × 400, 560 × 465, 594 × 570, 800 × 320 and a tall phone at normal and 150% text size. Rotate through both sides of a camera cutout. With three-button navigation on the side, tap the center of the gear and verify that Settings opens.

At 560 × 320 dp, control another player and open Library. With a 24 dp side cutout and 24 dp bars at the top and bottom, scroll to a playlist. At both normal and 150% text size, check that the playlist row fits above the player and opens on tap. Check the same row with three-button navigation on the side. The device name should be visible beside the arrow, and tapping it should open Devices.

On Android, open a shared song, tap **Play Now**, then open **Add to Playlist** from Now Playing. With six editable playlists at 390 × 844 dp, check that the entire last row fits on first open at normal and 150% text size. Try an immediate upward swipe, background the app and reopen it. Repeat with a longer list, scroll to the end and tap the last row. Check that the selected playlist gains the song once. Repeat directly from the shared song and from a song menu in a shared album. Queue a song and immediately open the picker. Check that the queue confirmation clears and that no rows move. After a successful save, check the playlist name below the status bar and tap through the confirmation. Repeat with a failed save and check that retry works.

Check list sheets at 560 × 320 dp and 150% text. Open a seasonal mix, swipe up from its heading and play the last song. Repeat after returning from the background. From a scrolled playlist, open an album and check that its heading is visible. Select the last recipient in Share, check that Share remains reachable, then check Done on the result. In Download options, let one of several songs be refused and check that its next step stays in reach below the list, also after ten seconds and at 320 × 640 dp. Open New Playlist and scroll to Description. In the removal confirmation, scroll past a long list of listeners and cancel.

Check **Hide from my mixes** on a shared song and album at normal and 150% text. On a 390 dp phone, the full label should fit on one line with Cancel below it. Check the German label at 320 dp. Verify that the explanation mentions the one-star rating and that hiding an album shows the total number of songs. Test both actions with sample music.

For new Android sheets, use `SheetList` with `sheetSection` for the heading and `items` for the rows. Use `SheetContent` when an action needs to stay visible while the list scrolls. Call `FloatingNotice` inside the sheet for temporary messages. It floats below the status bar in a separate window so it never changes the scroll range. Verify that only the front sheet shows a message and that all visible rows stay in place as it appears and disappears. Add a case to `SheetScrollingTest` that checks the final row’s complete bounds and taps it.

At 320 × 560 dp with a 48 dp cutout and a 24 dp gesture bar, check that all five rating stars fit above the local playback controls. When controlling another player, check both timestamps and the full volume control, then scroll to the ratings. At 400 × 400 dp, open the preview explanation, check that the cover and title stay clear of it, dismiss it and scroll to Drop, Favorite & keep and Keep. At normal text size the cover shrinks far enough there to show them and the stars without scrolling.

Play new songs on one client and control it from another. Press **Drop** twice quickly: one song leaves, on both. Press **Undo**, then Previous: the song is back at its place. Press **Keep** and pause: it stays kept on both. Turn off the network of either client for a few seconds: the buttons go pale in their places and work again after it. Close the client that plays: control ends after a minute with a message. `e2e/tests/remote-decisions.spec.ts` does the same with two browser windows, and `RemoteDecisionTest` and `TvConnectTest` cover the phone and a TV without its screen.

Check that Previous, Play or Pause, and Next stay visible while scrolling. Drag the seek bar, scroll vertically starting on it, then open Lyrics. The line that is sung must be whole, and the seek bar, the choices and the stars must still be reachable, also at 320 × 488 and 400 × 400 dp and on a website of 360 × 512 px. Repeat while controlling another device and check the volume. Close the player and compare the divider gaps, both with a song loaded and after clearing the queue. With no local song, only the tabs should remain. An idle remote player keeps its name and a muted Play icon without a seek bar or format badge.

On the mini-player, hold a sideways swipe from the title across Play. The whole row should stay highlighted, even if you reverse direction. Return to the start and release. The song and queue should stay put. Repeat from Play and finish a left swipe to advance once. Check that dragging the seek bar never lights the song row. With a mouse, point at the cover, each button and the empty space between them. The empty space should stay clear. Repeat at 560 × 320 with three-button navigation and 150% text to check the space for the title.

## Refreshing the screenshots

### Android

The README opens with two captures from the [Android app](#android-and-android-auto-android). Use a portrait emulator with a sample library and album art. Set `ANDROID_SERIAL` to that emulator's serial from `adb devices`. The current pair uses a 1080 × 2322 display at 390 dpi with gesture navigation.

1. Start a track on Home. Wait for artwork to load and any temporary messages to clear. Capture the full screen with the mini player and all four tabs visible.
   ```bash
   adb -s "$ANDROID_SERIAL" exec-out screencap -p > screenshots/mobile.png
   ```
2. Tap the title in the mini player to open Now Playing. Keep the same track and display settings.
   ```bash
   adb -s "$ANDROID_SERIAL" exec-out screencap -p > screenshots/mobile-player.png
   ```
3. Check both images side by side for matching artwork, song and rating. Check for private details, clipped controls and notifications before committing. Update the README alt text if the sample changes.

### Web

The desktop gallery uses the [seeded local build](#seeded-local-dev-build). Its sample library and mock Navidrome provide the albums, artwork and playback. Playwright stages the service checks, transfers and library statistics in the browser.

Install the web build tools, `sqlite3` and `ffmpeg`. From the repository root, run

```bash
npm ci
(cd e2e && npm ci && npx playwright install chromium)
./scripts/dev-seeded.sh up --local-only --build
(cd e2e && E2E_BASE_URL=http://127.0.0.1:9766 npm run screenshots)
./scripts/dev-seeded.sh down
```

The mobile web test saves its images under `e2e/test-results/` so refreshing the web gallery leaves the Android screenshots intact.
