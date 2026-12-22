# Soulbeet

**Owning your music shouldn't feel like 2004.**

Soulbeet is a mobile-first, self-hosted music player powered by Navidrome and beets. Search across sources, download missing tracks in one tap, and organize your library from your phone.

[Quick start](#quick-start) · [More screenshots](#screenshots)

<p align="center">
  <a href="screenshots/mobile.png"><img src="screenshots/mobile.png" alt="Android Home with recent playlists, albums and Paper Lanterns in the mini player" width="300" /></a>
  <a href="screenshots/mobile-player.png"><img src="screenshots/mobile-player.png" alt="Android Now Playing with the Glass Atlas artwork, four-star rating and playback controls" width="300" /></a>
  <br />
  <sub>Home and Now Playing on Android</sub>
</p>

Discover new music and listen on Android, [Android TV](docs/clients.md#android-tv), Android Auto, desktop, or the web. You can also ask your [AI assistant](docs/mcp.md) to build a playlist from your library.

[![Docker Pulls](https://img.shields.io/docker/pulls/docccccc/soulbeet)](https://hub.docker.com/r/docccccc/soulbeet)
[![Docker Image Size](https://img.shields.io/docker/image-size/docccccc/soulbeet)](https://hub.docker.com/r/docccccc/soulbeet/tags)
[![Docker Image Version](https://img.shields.io/docker/v/docccccc/soulbeet)](https://hub.docker.com/r/docccccc/soulbeet/tags)

[![GitHub Actions Workflow Status](https://img.shields.io/github/actions/workflow/status/terry90/soulbeet/image-build-push.yml)](https://github.com/terry90/soulbeet/actions)
[![GitHub License](https://img.shields.io/github/license/terry90/soulbeet)](https://github.com/terry90/soulbeet)
[![GitHub Repo stars](https://img.shields.io/github/stars/terry90/soulbeet)](https://github.com/terry90/soulbeet)

## Quick Start (2 Minutes)
<a id="quick-start"></a>

Requires Docker and Docker Compose (AMD64 and ARM64 supported).

1. **Download `compose.yaml`**:
   ```bash
   curl -O https://raw.githubusercontent.com/terry90/soulbeet/master/compose.yaml
   ```
   Optional: point to an existing music folder with `MUSIC_DIR=/path/to/music` (or download [`.env.example`](.env.example) as `.env` to customize paths, ports, `SLSKD_API_KEY`, or image tags). Keep `./soulbeet-data` (`/data`) on a local disk so SQLite stays safe from NFS/SMB locking issues, and make sure `/downloads` and `/music` point to the same physical folders mounted into slskd (`/app/downloads`) and Navidrome (`/music`).

2. **Start the stack** (Soulbeet, Navidrome, and slskd pre-wired together):
   ```bash
   docker compose up -d
   ```

3. **Create your Navidrome account and sign in to Soulbeet**:
   - Open Navidrome at **`http://localhost:4533`** and create your first admin user (using the same username you want in Soulbeet, such as `admin`).
   - Open Soulbeet at **`http://localhost:9765`**, sign in with `admin` / `admin`, and choose your new password. Your personal library folder (`/music/admin`) is created automatically, and no manual `SECRET_KEY` or `beets_config.yaml` setup is needed.
   - Follow the **Admin Setup Checklist** on Home. Link Navidrome in **Settings > Account**. Add your slskd API key or enable another download source in **Settings > Connections**. Check **Service status** in **Settings > System**.
   - On an empty library, open **Home** to import a public playlist from Spotify, YouTube Music, Deezer or ListenBrainz, scan a music folder, or set up an assistant. You can dismiss the guide and bring it back while your library is empty.

Want AcoustID fingerprinting (`:latest-medium`) or cover art, lyrics, ReplayGain, YouTube Music, and local audio analysis for Endless playback, Daily Mixes, Play a Mood, and Track Sound Profiles (`:latest-full`)? Set `SOULBEET_TAG=latest-medium` or `SOULBEET_TAG=latest-full` in `.env`:

<table>
  <thead>
    <tr>
      <th align="left" width="80">Tier</th>
      <th align="left" width="145">Release Tag</th>
      <th align="center" width="165">Image Size</th>
      <th align="left">Included Extras</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td><strong>light</strong></td>
      <td><code>:latest</code></td>
      <td align="center" width="165"><a href="https://hub.docker.com/r/docccccc/soulbeet/tags"><img src="https://img.shields.io/docker/image-size/docccccc/soulbeet/latest" alt="Docker Image Size (light)" /></a></td>
      <td>Lean baseline: beets (<code>musicbrainz</code>, <code>mbtwopass</code>). Endless, Play a Mood, and Daily Mixes use music graph and library metadata matching (<code>SONIC=false</code>).</td>
    </tr>
    <tr>
      <td><strong>medium</strong></td>
      <td><code>:latest-medium</code></td>
      <td align="center" width="165"><a href="https://hub.docker.com/r/docccccc/soulbeet/tags"><img src="https://img.shields.io/docker/image-size/docccccc/soulbeet/latest-medium" alt="Docker Image Size (medium)" /></a></td>
      <td><code>light</code> + AcoustID fingerprinting (<code>chroma</code>, <code>fpcalc</code>). Keeps image lean (<code>SONIC=false</code>).</td>
    </tr>
    <tr>
      <td><strong>full</strong></td>
      <td><code>:latest-full</code></td>
      <td align="center" width="165"><a href="https://hub.docker.com/r/docccccc/soulbeet/tags"><img src="https://img.shields.io/docker/image-size/docccccc/soulbeet/latest-full" alt="Docker Image Size (full)" /></a></td>
      <td><code>medium</code> + <code>mbenrich</code>, <code>fetchart</code>, <code>embedart</code>, <code>lyrics</code>, <code>lastgenre</code>, <code>scrub</code>, <code>replaygain</code>, static <code>ffmpeg</code>, <code>/opt/ytdlp</code> (<code>YTDLP=true</code>), and <code>/opt/sonic</code> (<code>SONIC=true</code>: <code>onnxruntime</code> + local audio analysis models for style, mood, tempo, key, and energy).</td>
    </tr>
  </tbody>
</table>

See [Beets plugins](docs/beets-plugins.md) for full tier details and [NOTICE](NOTICE) for third-party model and binary licensing in the `:full` image (MTG-UPF Essentia ONNX model weights are licensed under CC-BY-NC-SA 4.0; Soulbeet's own source code remains MIT-licensed).

## Bringing an Existing Music Library?

Already have MP3s or FLACs on disk? You can scan them before choosing how to import them.

1. Place your files in your personal folder (`/music/<username>`) or make sure your existing folder is mounted under `/music`.
2. Choose **Import from disk** on Home or **Settings > My Library > Import music**. Check the scan preview. For an approved external folder, Soulbeet copies and organizes the music, leaving the originals in place.
3. For your personal library, choose how to handle the files.
   - **Leave files untouched** is the default. Soulbeet reads existing tags and leaves names, folders and tags alone.
   - **Tag In-Place** updates tags without moving or renaming files.
   - **Tag & Organize** matches tracks with MusicBrainz and arranges them by artist and album. Moving files in your personal library can reset play counts or ratings.
4. Review uncertain matches in **Activity > Match Picker**. You can select a release, register the files as they are or skip them.

See [Existing library import](docs/beets.md#existing-library-import) for details about files you have already indexed.

## Screenshots

![Home on a wide screen with recent albums, mixes and the queue open](screenshots/home.png)

| Discover and Daily Mixes | Play a Mood |
| :---: | :---: |
| ![Seasonal picks and Daily Mixes](screenshots/discover.png) | ![Finding tracks by energy, tempo and mood](screenshots/vibe.png) |

| Album | Library Insights |
| :---: | :---: |
| ![Night Garden track list and ratings](screenshots/album.png) | ![Listening history, ratings and favorite genres](screenshots/dashboard.png) |

| Search | Active transfers |
| :---: | :---: |
| ![Track and album search results](screenshots/search.png) | ![Download progress for an album and a track](screenshots/downloads.png) |

| Library Care | Service status |
| :---: | :---: |
| ![Finding missing artwork, lyrics and duplicate tracks](screenshots/library-care.png) | ![Service checks in System settings](screenshots/settings.png) |

[First run with an empty library](screenshots/onboarding.png) · [Browse all screenshots](./screenshots)

## Core Features

- **Discovery** downloads songs for you to try once you have a music folder and listening history. New accounts start with three mixes of ten songs and seven days to review each pick. [Counting previews in listening history](docs/clients.md#discovery-previews-in-listening-history) is optional and starts off.
- **Playlist import**. Press **Import Playlist** in Library on the web, desktop or Android and paste the link of a public playlist: up to 500 tracks, or up to 100 for Spotify. Choose the songs, then follow the import on Home or in Activity. [Reviewing a playlist](docs/clients.md#reviewing-a-playlist-before-importing-it) explains each step. If a track needs a match, open **Activity > Imports** and press [**Choose match** to compare recordings, or open its menu to try again or keep the tags](docs/beets.md#skipped-imports). On an empty library you can also scan a folder or set up an assistant.
- **Play a Mood, Living Mixes, Track Sound Profile & Your Sound**: Start instantly with 1-tap Quick Moods (`Late Night Calm`, `Upbeat & Sunny`, `Focus Instrumental`, `Deep Cuts`) or dial in energy, pace, feel, style, era, and rotation in **Play a Mood**. Save any session as a custom **Living Mix** with weather, schedule, and taste rules alongside adaptive **Daily Mixes** and weather-reactive **Moment Mixes**. Open any track's **Track Sound Profile** for **Sounds Like This** and **Drift From Here** (with offline fallback on Desktop and Android), and explore your **Your Sound** listening portrait. See [Discovery](docs/discovery.md).
- **Library Care** lets you review missing lyrics and artwork, check duplicates and find low-bitrate music. For problems playing or importing songs, check **Settings > Account > Service status**. See [Health Check](docs/health-check.md).
- **Listening across devices**. Open **Settings > Account > Link a Device** on any device that is already signed in, then scan the QR code on Android or enter the server address and pairing code on desktop. Both apps also support browser sign-in. Open an album from desktop Search without starting playback, then choose a track or save it for offline listening. Android supports Android Auto, the system share sheet, a home screen widget and a sleep timer. Download Linux and Windows builds or [build the macOS app from source](docs/development.md#building-the-macos-app). See [Clients](docs/clients.md) and [Single sign-on](docs/sso.md).
- **Playback** continues with similar songs when the queue runs low. Adjust music variety under **Settings > General** or start a radio station from any song. Use **Advanced** to adjust queue timing for your account or volume leveling for this player. See [Endless](docs/endless.md).
- **Find and play music** from your library or an enabled download source. New accounts automatically look for better copies of eligible downloads and replace the old files. Review **Settings > My Library > Download quality** to change this. See [Download sources](docs/download-backends.md).
- **Household sharing** adds songs or albums to another listener’s library. Choose whether to receive music in **Settings > My Library**. Control alerts separately under **General**. For multi-user households, keep listener accounts as non-admins in Navidrome and configure a dedicated [Navidrome Admin Service Account](docs/configuration.md#multi-user-navidrome-admin-service-account) in **Settings > Connections**.
- **AI assistants**. Connect Claude, ChatGPT, Cursor or another MCP client over OAuth 2.1. On Home, choose **Ask an AI assistant** for the address advertised by your server and setup instructions. You can ask for song suggestions before connecting Navidrome. You need a linked Navidrome account to save playlists. See [MCP Server](docs/mcp.md).

## Documentation

Read the [changelog](CHANGELOG.md) for recent changes. See [localization](docs/localization.md) for English, French, German, Spanish and Russian support.

| Category | Guide | What it covers |
| :--- | :--- | :--- |
| **Setup & Ops** | [Configuration](docs/configuration.md) | Environment variables, `compose.yaml` defaults, reverse proxy & WebSockets, single-folder libraries, and web UI settings |
| **Setup & Ops** | [Health Check](docs/health-check.md) | `/healthz` probes, Service status, Library Care Studio overview, and `:full` audio analysis diagnostics |
| **Setup & Ops** | [Single Sign-On](docs/sso.md) | OpenID Connect login, zero-reconfig native Browser SSO (Android & Desktop), QR Device Pairing, and reverse-proxy header auth |
| **Setup & Ops** | [Upgrading](docs/upgrading.md) | Upgrade notes, legacy folder migration, and breaking changes |
| **Listening** | [Clients](docs/clients.md) | Web Studio Player, Soulbeet Connect, Linux, Windows and macOS desktop apps, Android, Android TV and Android Auto |
| **Listening** | [Endless](docs/endless.md) | Endless continuous playback, local audio analysis (`:full`), offline neighbor sync, and unified Start Radio |
| **Listening** | [Discovery](docs/discovery.md) | Play a Mood, Living Mixes, Daily Mixes, Weather Moment Mixes, Track Sound Profile, Your Sound, Seasonal Packs, and Triage Mode |
| **Tagging** | [Beets](docs/beets.md) | Existing library import, import flags, skipped matches, album mode, and library databases |
| **Tagging** | [Beets Plugins](docs/beets-plugins.md) | Image tiers (`:latest`, `:latest-medium`, `:latest-full`) and custom drop-in plugins |
| **Sources** | [Download Backends](docs/download-backends.md) | Unified search, multi-backend acquisition, and 1-tap Acquire & Play |
| **Sources** | [Internet Archive](docs/archive.md) | Archive.org search, downloads, and MD5 verification |
| **Sources** | [YouTube Music](docs/ytdlp.md) | yt-dlp / ytmusicapi Opus downloads in the `:latest-full` image |
| **Sources** | [NetEase (GD Studio)](docs/gdstudio.md) | GD Studio API budget, MD5 checks, and tagging behavior |
| **Sources** | [Direct Connect](docs/direct-connect.md) | Connecting an AirDC++ Web Client for DC hubs and TTH verification |
| **AI & Dev** | [MCP Server](docs/mcp.md) | OAuth setup, reverse proxy configs, available tools, and safety guards |
| **AI & Dev** | [Development](docs/development.md) | Building from source (`docker-compose.dev.yml`), tests, desktop/Android builds, and screenshots |
