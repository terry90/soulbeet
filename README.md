# Soulbeet

**Owning your music shouldn't feel like 2004.**

[![Docker Pulls](https://img.shields.io/docker/pulls/docccccc/soulbeet)](https://hub.docker.com/r/docccccc/soulbeet)
[![Docker Image Size](https://img.shields.io/docker/image-size/docccccc/soulbeet)](https://hub.docker.com/r/docccccc/soulbeet/tags)
[![Docker Image Version](https://img.shields.io/docker/v/docccccc/soulbeet)](https://hub.docker.com/r/docccccc/soulbeet/tags)

[![GitHub Actions Workflow Status](https://img.shields.io/github/actions/workflow/status/terry90/soulbeet/image-build-push.yml)](https://github.com/terry90/soulbeet/actions)
[![GitHub License](https://img.shields.io/github/license/terry90/soulbeet)](https://github.com/terry90/soulbeet)
[![GitHub Repo stars](https://img.shields.io/github/stars/terry90/soulbeet)](https://github.com/terry90/soulbeet)

Soulbeet is a self-hosted music player, downloader, library organizer, and discovery studio powered by Navidrome and beets. Search for any track or album, acquire missing music in one tap across multiple sources, and listen on the web, desktop, Android, Android Auto, or through your AI assistant via MCP.

<p align="center">
  <img src="screenshots/home.png" alt="Soulbeet Studio Home" width="100%" />
</p>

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
   - Follow the **Admin Setup Checklist** on the Home page to link your Navidrome account (**Settings > Account & Apps**), add your slskd API key (or enable another download source in **Settings > Connections & Backends**; `SLSKD_URL` is pre-filled from `compose.yaml`), and check plain-English **System Readiness** under **Settings > System & Health**.
   - While your library is empty, use the **First-Run Onboarding** workbench on the Home page to bring in your first music: paste a public playlist link from Spotify, YouTube Music, Deezer, or ListenBrainz (up to 500 tracks), scan an existing music folder on disk, or connect an AI assistant over MCP with a ready-to-paste starter prompt.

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

Already have MP3s or FLACs on disk? You can import them into Soulbeet in one click (even when 0 tracks are currently indexed):

1. Place your files in your personal folder (`/music/<username>`) or make sure your existing folder is mounted under `/music`.
2. On a fresh library, pick **Import from disk** right on the Home onboarding workbench (or open **Settings > Library & Quality > Import Existing Library** anytime). External folders are copied into your personal library so your original files stay untouched.
3. Pick an import mode:
   - **Tag & Organize** (recommended, selected by default on the Home onboarding workbench): matches tracks with MusicBrainz, writes clean tags, and organizes files neatly into your library folder.
   - **Tag In-Place**: updates tags without moving or renaming your existing files.
   - **Register As-Is**: registers your files in Soulbeet's beets database using their current tags without modifying them.
4. Any albums beets is unsure about show up in the **Match Picker** on the **Activity** page so you can pick the right release or import them as-is. Skipping or cancelling never deletes your files.

## Screenshots

| First-Run Onboarding | System Readiness |
| :---: | :---: |
| ![Soulbeet First-Run Onboarding](screenshots/onboarding.png) | ![Soulbeet System Readiness](screenshots/settings.png) |

| Play a Mood | Library Care Studio |
| :---: | :---: |
| ![Soulbeet Play a Mood](screenshots/vibe.png) | ![Soulbeet Library Care Studio](screenshots/library-care.png) |

| Discovery & Daily Mixes | Library Stats Bento |
| :---: | :---: |
| ![Soulbeet Discovery](screenshots/discover.png) | ![Soulbeet Library Stats Bento](screenshots/dashboard.png) |

| Unified Multi-Backend Search | Active Transfers |
| :---: | :---: |
| ![Soulbeet Unified Search](screenshots/search.png) | ![Soulbeet Active Transfers](screenshots/downloads.png) |

<p align="center">
  <img src="screenshots/mobile.png" alt="Soulbeet Mobile" width="280" />
</p>

More screenshots (`home`, `onboarding`, `vibe`, `library-care`, `discover`, `search`, `album`, `dashboard`, `downloads`, `settings`, `mobile`): [screenshots](./screenshots)

## Core Features

- **First-Run Onboarding & Playlist Import**: Start a fresh library right from the Home onboarding workbench: import public playlists (up to 500 tracks) from Spotify, YouTube Music, Deezer, or ListenBrainz with lossless-first acquisition and in-order playlist building, scan an existing music folder on disk with **Tag & Organize** preselected, or jump straight to **Search & Acquire** and **Taste & Weather** while a live warming-up ribbon tracks your first imports. You can dismiss or restore the guide anytime while your library is empty.
- **Play a Mood, Living Mixes, Track Sound Profile & Your Sound**: Start instantly with 1-tap Quick Moods (`Late Night Calm`, `Upbeat & Sunny`, `Focus Instrumental`, `Deep Cuts`) or dial in energy, pace, feel, style, era, and rotation in **Play a Mood**. Save any session as a custom **Living Mix** with weather, schedule, and taste rules alongside adaptive **Daily Mixes** and weather-reactive **Moment Mixes**. Open any track's **Track Sound Profile** for **Sounds Like This** and **Drift From Here** (with offline fallback on Desktop and Android), and explore your **Your Sound** listening portrait. See [Discovery](docs/discovery.md).
- **Library Care Studio & System Readiness**: Audit your personal library for missing cover art and lyrics with dry-run previews and cancellable background backfill, clean up duplicate tracks protected by household deletion safety, find and upgrade low-bitrate tracks to lossless FLAC, safely retag or rematch tracks in place without breaking Navidrome playlists, and review plain-English **System Readiness** under **Settings > System & Health**. See [Health Check](docs/health-check.md).
- **Zero-Friction Household & Mobile Experience**: Link phones and desktops in 3 seconds with QR **Link a Device** (`Settings > Account & Apps`), sign in with zero-reconfig native Browser SSO on Android and Desktop, and send tracks, albums, or playlists from Spotify, YouTube Music, Deezer, or ListenBrainz via the Android OS Share Sheet or Web PWA share target. Android adds Smart Auto quality (Wi-Fi FLAC / Cellular Opus), Sleep Timer, lockscreen media controls, a 4x2 Glance Home Screen widget, and offline Android Auto parity, while Desktop ships as a self-contained Linux AppImage, single-file Linux Flatpak, and Windows app. See [Clients](docs/clients.md) and [Single Sign-On](docs/sso.md).
- **Web Studio Player & Endless Continuous Playback**: Stream directly from Navidrome with URL-synced tabs, a persistent desktop right drawer (Queue, synced karaoke Lyrics, Track Inspector), a unified Transfers drawer, inline star rating, `?` keyboard shortcuts, Command Palette (`Ctrl+K`), ReplayGain volume normalization, and **Soulbeet Connect** playback handoff across devices. Keep music flowing automatically with ON-by-default **Endless** mode (`Tight`, `Balanced`, `Adventurous`), live skip steering, unified **Start Radio**, and optional 100% local audio analysis on `:latest-full` with zero cloud uploads and zero idle RAM. See [Endless](docs/endless.md).
- **1-Tap Acquire & Play across Multiple Backends**: Search your library and MusicBrainz in one place, then tap any unowned track to acquire and start playing automatically. Supports **Soulseek** (via slskd) plus optional **Internet Archive**, **YouTube Music**, **NetEase (GD Studio)**, and **Direct Connect (AirDC++)**, with optional background FLAC upgrades when you keep or star a track. See [Download Backends](docs/download-backends.md).
- **1-Click Household Track & Album Sharing & Clickable Share Notifications**: Each user gets a personal library folder (`/music/<username>`) and dedicated Navidrome library. Share any track or full album with household members in one click using CoW reflinks (or filesystem hardlinks on ext4): zero extra disk space, independent libraries, and independent 1-star deletion (deleting a shared track only removes your copy, never anyone else's). Recipients receive clickable share notifications via the Web Notifications drawer, opt-in Web Push alerts (**Settings > General & Playback > Browser Notifications**), and Android Share Notifications (live WebSocket plus 15-minute WorkManager polling without FCM, `soulbeet://share` and `soulbeet://notifications`), opening `/shared/:batch_id` in a non-hijacking **"Shared With You"** preview (`Play Now`, `Play Next`, `Add to Queue`, `Open Album`). For multi-user households, keep listener accounts as non-admin in Navidrome and configure a dedicated [Navidrome Admin Service Account](docs/configuration.md#multi-user-navidrome-admin-service-account) in **Settings > Connections & Backends**.
- **AI Assistant Ready (MCP Server)**: Connect Claude, ChatGPT, Cursor, or any MCP client over OAuth 2.1 (`https://your-domain/mcp`) and ask for albums, playlists, or library audits in plain English. Fresh libraries include a guided 3-step setup on the Home workbench with your auto-derived MCP URL, client instructions, and editable starter prompts across 4 vibe presets; destructive file actions stay off until you enable them in **Connected Apps**. See [MCP Server](docs/mcp.md).

## Documentation

| Category | Guide | What it covers |
| :--- | :--- | :--- |
| **Setup & Ops** | [Configuration](docs/configuration.md) | Environment variables, `compose.yaml` defaults, reverse proxy & WebSockets, single-folder libraries, and web UI settings |
| **Setup & Ops** | [Health Check](docs/health-check.md) | `/healthz` probes, plain-English System Readiness, Library Care Studio overview, and `:full` audio analysis diagnostics |
| **Setup & Ops** | [Single Sign-On](docs/sso.md) | OpenID Connect login, zero-reconfig native Browser SSO (Android & Desktop), QR Device Pairing, and reverse-proxy header auth |
| **Setup & Ops** | [Upgrading](docs/upgrading.md) | Upgrade notes, legacy folder migration, and breaking changes |
| **Listening** | [Clients](docs/clients.md) | Web Studio Player, Soulbeet Connect, Linux/Windows Desktop apps, and Android / Android Auto |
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
