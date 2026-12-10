# Soulbeet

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
   - Follow the **Admin Setup Checklist** on the Home page to link your Navidrome account (**Settings > Users**), add your slskd API key (or enable another download source in **Settings > Config > Connections**; `SLSKD_URL` is pre-filled from `compose.yaml`), and verify beets and storage mount health.

Want AcoustID fingerprinting (`:latest-medium`) or cover art, lyrics, ReplayGain, YouTube Music, and local Sonic audio analysis for Endless playback (`:latest-full`)? Set `SOULBEET_TAG=latest-medium` or `SOULBEET_TAG=latest-full` in `.env`:

<table>
  <thead>
    <tr>
      <th align="left" width="80">Tier</th>
      <th align="left" width="145">Release Tag</th>
      <th align="center" width="185">Image Size</th>
      <th align="left">Included Extras</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td><strong>light</strong></td>
      <td><code>:latest</code></td>
      <td align="center" width="185"><a href="https://hub.docker.com/r/docccccc/soulbeet/tags"><img src="https://img.shields.io/docker/image-size/docccccc/soulbeet/latest?style=for-the-badge&amp;label=size" alt="Docker Image Size (light)" /></a></td>
      <td>Lean baseline: beets (<code>musicbrainz</code>, <code>mbtwopass</code>). Endless uses music graph + metadata matching (<code>SONIC=false</code>).</td>
    </tr>
    <tr>
      <td><strong>medium</strong></td>
      <td><code>:latest-medium</code></td>
      <td align="center" width="185"><a href="https://hub.docker.com/r/docccccc/soulbeet/tags"><img src="https://img.shields.io/docker/image-size/docccccc/soulbeet/latest-medium?style=for-the-badge&amp;label=size" alt="Docker Image Size (medium)" /></a></td>
      <td><code>light</code> + AcoustID fingerprinting (<code>chroma</code>, <code>fpcalc</code>). Keeps image lean (<code>SONIC=false</code>).</td>
    </tr>
    <tr>
      <td><strong>full</strong></td>
      <td><code>:latest-full</code></td>
      <td align="center" width="185"><a href="https://hub.docker.com/r/docccccc/soulbeet/tags"><img src="https://img.shields.io/docker/image-size/docccccc/soulbeet/latest-full?style=for-the-badge&amp;label=size" alt="Docker Image Size (full)" /></a></td>
      <td><code>medium</code> + <code>mbenrich</code>, <code>fetchart</code>, <code>embedart</code>, <code>lyrics</code>, <code>lastgenre</code>, <code>scrub</code>, <code>replaygain</code>, static <code>ffmpeg</code>, <code>/opt/ytdlp</code> (<code>YTDLP=true</code>), and <code>/opt/sonic</code> (<code>SONIC=true</code>: <code>onnxruntime</code> + <code>discogs-effnet-bsdynamic-1</code> local audio embeddings).</td>
    </tr>
  </tbody>
</table>

See [Beets plugins](docs/beets-plugins.md) for full tier details and [NOTICE](NOTICE) for third-party model and binary licensing in the `:full` image (`discogs-effnet-bsdynamic-1.onnx` is licensed under CC-BY-NC-SA 4.0; Soulbeet's own source code remains MIT-licensed).

## Bringing an Existing Music Library?

Already have MP3s or FLACs on disk? You can import them into Soulbeet in one click (even when 0 tracks are currently indexed):

1. Place your files in your personal folder (`/music/<username>`) or make sure your existing folder is mounted under `/music`.
2. Open **Settings > Library** (or use **Import Existing Library** from the Home setup card) and select **Import Existing Library**.
3. Pick an import mode:
   - **Tag & Organize** (recommended): matches tracks with MusicBrainz, writes clean tags, and organizes files neatly into your library folder.
   - **Tag In-Place**: updates tags without moving or renaming your existing files.
   - **Register As-Is**: registers your files in Soulbeet's beets database using their current tags without modifying them.
4. Any albums beets is unsure about show up in the **Match Picker** on the **Activity** page so you can pick the right release or import them as-is. Skipping or cancelling never deletes your files.

## Screenshots

| Discovery 2.0 & Fast Triage | Library Stats Bento |
| :---: | :---: |
| ![Soulbeet Discovery 2.0](screenshots/discover.png) | ![Soulbeet Library Stats Bento](screenshots/dashboard.png) |

| Unified Multi-Backend Search | Active Transfers |
| :---: | :---: |
| ![Soulbeet Unified Search](screenshots/search.png) | ![Soulbeet Active Transfers](screenshots/downloads.png) |

<p align="center">
  <img src="screenshots/mobile.png" alt="Soulbeet Mobile" width="280" />
</p>

More screenshots (`home`, `discover`, `search`, `album`, `dashboard`, `downloads`, `settings`, `mobile`): [screenshots](./screenshots)

## Core Features

- **Web Studio Player & Native Clients**: Stream directly from Navidrome with synced karaoke lyrics, keyboard shortcuts, command palette (`Ctrl+K`), Library Stats Bento, and **Soulbeet Connect** playback handoff across the Web UI, Linux/Windows Desktop app, Android, and Android Auto (offline SQLite mirror, FLAC/Opus cache, background sync). See [Clients](docs/clients.md).
- **Endless Continuous Playback & Local Sonic Analysis**: Keep music flowing automatically after your queue ends with ON-by-default **Endless** mode (`Tight`, `Balanced`, `Adventurous`), live skip steering, unified **Start Radio**, and offline sonic continuation on Desktop, Android, and Android Auto. On `:latest-full`, an isolated `/opt/sonic` worker runs local `discogs-effnet-bsdynamic-1` audio embeddings plus BPM, Camelot key, and energy extraction on your own server with zero cloud uploads and zero idle RAM. See [Endless](docs/endless.md).
- **1-Tap Acquire & Play across Multiple Backends**: Search your library and MusicBrainz in one place, then tap any unowned track to acquire and start playing automatically. Supports **Soulseek** (via slskd) plus optional **Internet Archive**, **YouTube Music**, **NetEase (GD Studio)**, and **Direct Connect (AirDC++)**. See [Download Backends](docs/download-backends.md).
- **Discovery 2.0**: Personalized **Seasonal Packs**, on-demand **Moment Mixes** (Drive, Morning, Focus, Late Night), fast **Triage Mode** (Keep / Drop with undo), and rolling discovery profiles powered by your Navidrome and ListenBrainz listening history. See [Discovery](docs/discovery.md).
- **1-Click Household Track & Album Sharing**: Each user gets a personal library folder (`/music/<username>`) and dedicated Navidrome library. Share any track or full album with household members in one click using CoW reflinks (or filesystem hardlinks on ext4): zero extra disk space, independent libraries, and independent 1-star deletion (deleting a shared track only removes your copy, never anyone else's). For multi-user households, keep listener accounts as non-admin in Navidrome and configure a dedicated [Navidrome Admin Service Account](docs/configuration.md#multi-user-navidrome-admin-service-account) in **Settings > Library**.
- **AI Assistant Ready (MCP Server)**: Connect Claude, ChatGPT, Cursor, or any MCP client over OAuth (`https://your-domain/mcp`) and ask for albums, playlists, or library audits in plain English. See [MCP Server](docs/mcp.md).

## Documentation

| Category | Guide | What it covers |
| :--- | :--- | :--- |
| **Setup & Ops** | [Configuration](docs/configuration.md) | Environment variables, `compose.yaml` defaults, reverse proxy & WebSockets, single-folder libraries, and web UI settings |
| **Setup & Ops** | [Health Check](docs/health-check.md) | `/healthz` endpoint for Docker Compose and Kubernetes probes |
| **Setup & Ops** | [Single Sign-On](docs/sso.md) | OpenID Connect login with Pocket ID, Authelia, Authentik, or Keycloak |
| **Setup & Ops** | [Upgrading](docs/upgrading.md) | Upgrade notes, legacy folder migration, and breaking changes |
| **Listening** | [Clients](docs/clients.md) | Web Studio Player, Soulbeet Connect, Desktop app, and Android / Android Auto |
| **Listening** | [Endless](docs/endless.md) | Endless continuous playback, local Sonic audio analysis (`:full`), offline sonic sync, and unified Start Radio |
| **Listening** | [Discovery](docs/discovery.md) | Discovery 2.0, Seasonal Packs, Moment Mixes, Triage Mode, and auto-delete |
| **Tagging** | [Beets](docs/beets.md) | Existing library import, import flags, skipped matches, album mode, and library databases |
| **Tagging** | [Beets Plugins](docs/beets-plugins.md) | Image tiers (`:latest`, `:latest-medium`, `:latest-full`) and custom drop-in plugins |
| **Sources** | [Download Backends](docs/download-backends.md) | Unified search, multi-backend acquisition, and 1-tap Acquire & Play |
| **Sources** | [Internet Archive](docs/archive.md) | Archive.org search, downloads, and MD5 verification |
| **Sources** | [YouTube Music](docs/ytdlp.md) | yt-dlp / ytmusicapi Opus downloads in the `:latest-full` image |
| **Sources** | [NetEase (GD Studio)](docs/gdstudio.md) | GD Studio API budget, MD5 checks, and tagging behavior |
| **Sources** | [Direct Connect](docs/direct-connect.md) | Connecting an AirDC++ Web Client for DC hubs and TTH verification |
| **AI & Dev** | [MCP Server](docs/mcp.md) | OAuth setup, reverse proxy configs, available tools, and safety guards |
| **AI & Dev** | [Development](docs/development.md) | Building from source (`docker-compose.dev.yml`), tests, desktop/Android builds, and screenshots |
