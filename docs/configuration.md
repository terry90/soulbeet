# Configuration

This page covers the ready-to-run `compose.yaml` defaults, the environment variables Soulbeet reads, and the settings kept in the web UI.

## Ready-to-run `compose.yaml` defaults

Running `docker compose up -d` with the root `compose.yaml` launches `soulbeet`, `navidrome`, and `slskd` pre-wired together. Copy `.env.example` to `.env` if you want to customize host paths (`MUSIC_DIR`, `DOWNLOADS_DIR`), exposed ports, or `SOULBEET_TAG`.

-   **Auto-generated `SECRET_KEY`**: you do not need to generate or pass `SECRET_KEY` manually. On first start, Soulbeet generates a random key and saves it to `/data/secret.key` inside `./soulbeet-data`. Back up `/data/secret.key` together with `soulbeet.db`.
-   **Baked-in `/app/beets_config.yaml`**: you do not need to extract or mount a `beets_config.yaml` file. Each image tier ships its own preconfigured `/app/beets_config.yaml` with the tier's plugins already enabled. Set `BEETS_CONFIG_OVERLAY` to override individual settings on top of the tier defaults, or `BEETS_CONFIG` to replace the shipped file completely.
-   **Single-folder-per-user layout**: each user gets a single personal music folder under `/music/<username>` (for example `/music/admin`, `/music/alice`), created automatically on setup or first sign-in. Each personal folder has its own beets library database under `/data/beets-libraries/` and its own dedicated Navidrome library.
-   **Why `ND_MUSICFOLDER=/music/_default`**: Navidrome's default library (Library ID 1) should point to an empty sibling folder (`/music/_default`) rather than `/music`. Soulbeet provisions a separate Navidrome library per user (`/music/alice`, `/music/bob`). When users share tracks or albums via CoW reflinks or filesystem hardlinks, keeping Library 1 on `/music/_default` ensures Navidrome never scans `/music` as an overlapping parent library and never shows duplicate tracks for shared items.
-   **Multi-user Navidrome Admin Service Account** (<a id="multi-user-navidrome-admin-service-account"></a>): In Navidrome, admin accounts unconditionally see every library and cannot be scoped to a single user's library. For multi-user households, keep human listener accounts as **non-admins** in Navidrome so each person only sees their own library, and give Soulbeet a dedicated Navidrome admin account (used only by Soulbeet, never for listening/rating) under **Settings > Connections & Backends** (or via `NAVIDROME_ADMIN_USER` and `NAVIDROME_ADMIN_PASSWORD` on first start). This lets Soulbeet trigger automatic library scans after shares/imports/retags, provision and sync per-user Navidrome libraries, and run Multi-Listener Delete Guard checks on rated tracks. Single-user setups where your own Navidrome account is an admin do not need this: Soulbeet falls back to your linked account automatically.

## Environment variables

| Variable | Description | Default |
|----------|-------------|---------|
| `DATABASE_URL` | Connection string for SQLite. The folder of the database file also holds `secret.key` and `beets-libraries`, the beets library database of each music folder (see [Library databases](beets.md#library-databases)). Keep it on a local disk: SQLite cannot lock files on most network shares | `sqlite:soulbeet.db` |
| `DOWNLOAD_PATH` | Path where slskd saves downloads | `/downloads` |
| `SECRET_KEY` | Signs sessions and encrypts stored Navidrome passwords and the server's Web Push VAPID private key. Optional: when unset, a key is generated on the first start and stored in `secret.key` next to the database, where it is read on later starts. A key you set of at least 32 bytes (`openssl rand -hex 32`) wins over that file. A shorter key is not used: Soulbeet signs with the generated key instead, and **Settings > System & Health** lists it under Security Checks until you remove it or set a longer one. Changing or losing the key signs everyone out, makes stored Navidrome passwords unreadable until each user enters theirs again (by signing in with it or under Connect Navidrome in **Settings > Account & Apps**), and regenerates the VAPID keypair while clearing existing browser push subscriptions until users re-enable Browser Notifications | generated |
| `SLSKD_URL` | Optional initial slskd server URL (for example `http://slskd:5030`). When no slskd URL is saved in the database yet, Soulbeet seeds this value on startup so fresh stacks work without manual first-run wiring | |
| `SLSKD_API_KEY` | Optional initial slskd API key seeded alongside `SLSKD_URL` on first startup when no slskd config exists in the database yet | |
| `SLSKD_SEARCH_INACTIVITY_SECS` | Optional. Seconds a Soulseek search waits after the last peer response before it ends. By default Soulbeet uses `15` seconds on the initial pass and automatically runs one patient retry (doubling the window up to `45` seconds, i.e. `30` seconds at the default) if fast peers return only filtered results, so most setups do not need to change this. Raise it when your network or VPN consistently receives late peer replies, keeping in mind higher values slow down interactive searches, background Discovery runs, and may cause MCP `find_sources` (45 s inline wait) to return `pending`. Whole seconds from `5` to `45`: non-negative values outside the range clamp at startup with a warning, and negative or non-integer values warn and fall back to the default | `15` |
| `NAVIDROME_URL` | Your Navidrome server URL. Optional: without it you log in with local accounts, and discovery playlists, rating sync and auto-delete are unavailable | |
| `NAVIDROME_ADMIN_USER` | Optional. Seeds a dedicated Navidrome admin service account username on first start (when none is saved in the database yet) for multi-user households where human listeners are non-admins in Navidrome. Still editable in **Settings > Connections & Backends** | |
| `NAVIDROME_ADMIN_PASSWORD` | Optional. Password seeded alongside `NAVIDROME_ADMIN_USER` on first start (stored encrypted under `SECRET_KEY` and never returned by the API) | |
| `NAVIDROME_PUBLIC_URL` | Optional. Externally reachable Navidrome URL advertised to browser and native clients via `/api/client/bootstrap` when you want clients to connect directly to Navidrome. When unset, `/api/client/bootstrap` returns `/api/navidrome-proxy` and Soulbeet automatically proxies allowlisted Subsonic browsing, cover art, and Range audio streaming through itself with zero CORS setup or extra exposed ports | |
| `NAVIDROME_MUSIC_PATH` | Optional. Where Soulbeet sees the root of Navidrome's default library. Set it when Soulbeet mounts that library at another path than Navidrome does (e.g. Navidrome at `/music`, Soulbeet at `/media/music`): deletion checks, the rating sync and the MCP tools use it to find Navidrome's songs on disk. Without it, Soulbeet learns where each library is from the files it imports | |
| `NAVIDROME_PROXY_USER_HEADER` | Optional. Outbound HTTP header name (for example `Remote-User`) sent by Soulbeet to Navidrome when Navidrome runs with `ND_REVERSEPROXYWHITELIST` and `ND_REVERSEPROXYUSERHEADER`, letting users without stored Navidrome passwords use Navidrome-backed features. See [sso.md](sso.md#reverse-proxy-header-authentication-and-navidrome-externalized-auth) | disabled |
| `REGISTRATION` | Who can create accounts: `navidrome` (accounts appear when a Navidrome user signs in), `admin` (only an admin creates accounts), `open` (anyone can register) | `navidrome` with `NAVIDROME_URL`, else `admin` |
| `REGISTRATION_RATE_LIMIT` | Maximum number of `/api/auth/register` attempts admitted per 5-minute window. Must be a positive integer (`>= 1`); invalid or zero values warn and fall back to the default | `10` |
| `BEETS_CONFIG` | Path to your beets config file. Replaces the shipped `/app/beets_config.yaml` (beets defaults still apply underneath) | `beets_config.yaml` |
| `BEETS_CONFIG_OVERLAY` | Optional path to a YAML overlay file merged on top of `BEETS_CONFIG` (default `/app/beets_config.yaml`). Lets you override individual settings (such as `paths:`, `match:`, or plugin options) without losing your image tier's plugins or defaults across upgrades. See [Beets configuration](beets.md#beets-configuration) | |
| `BEETS_PYTHON` | Python interpreter that runs beets imports and the config check. By default it is read from the `#!` line of `beet` (`/usr/bin/python3` in the image) | |
| `BEETS_ALBUM_MODE` | How UI downloads choose album vs singleton beets import mode: `auto` (albums as albums, tracks as singletons), `true` / `1` / `yes` (always album mode), or `false` / `0` / `no` (always singletons). See [Album mode](beets.md#album-mode-beets_album_mode) | `auto` |
| `PUBLIC_URL` | Optional. The public address (`https://host[:port]`, no path). When set, Soulbeet uses it instead of reading the address from request headers | |
| `VAPID_SUBJECT` | Optional. `https://` or `mailto:` contact identifier used as the VAPID `sub` claim when sending opt-in Web Push notifications to browser push services | `PUBLIC_URL` if set, else `https://soulbeet.app` |
| `TRUST_PROXY_HEADERS` | Whether to trust `Forwarded`, `X-Forwarded-Proto`, and `X-Forwarded-Host` headers when `PUBLIC_URL` is unset (`true` / `false`). Set to `false` when Soulbeet is exposed directly without a reverse proxy so callers cannot spoof forwarded host or scheme headers | `true` |
| `TRUST_PROXY_AUTH_HEADER` | Optional. Inbound HTTP header name (for example `Remote-User` or `X-Authentik-Username`) trusted for forward-auth proxy sign-in (`POST /api/auth/proxy-login`). Disabled by default and never honored unless `TRUST_PROXY_AUTH_CIDRS` is also explicitly configured. See [sso.md](sso.md#reverse-proxy-header-authentication-and-navidrome-externalized-auth) | disabled |
| `TRUST_PROXY_AUTH_CIDRS` | Optional. Comma-separated IPv4/IPv6 CIDR allowlist (for example `127.0.0.1/32,172.18.0.0/16,::1/128`) of reverse-proxy peer socket IPs permitted to supply `TRUST_PROXY_AUTH_HEADER`. Any invalid CIDR fails closed and disables inbound proxy header auth | disabled |
| `MUSICBRAINZ_HOST` | Optional. Override host for MusicBrainz API and web lookups (for example a local MusicBrainz mirror or test double). Leave unset to use the official MusicBrainz servers | `musicbrainz.org` |
| `SOULBEET_SONIC_WORKERS` | Optional (`:full` image only). Number of concurrent low-priority Python/ONNX workers (`worker.py` sets `os.nice(15)` in-process so low priority applies inside the distroless `:full` container too) used for background local audio analysis (`1` to `4`). Also adjustable live in **Settings > System & Health > Audio Analysis** | `1` |
| `SOULBEET_SONIC_DIR` | Optional (local development override). Directory containing `worker.py`, `models/discogs-effnet-bsdynamic-1.onnx`, and `lib/python3.x/site-packages` | `/opt/sonic` |
| `SOULBEET_SONIC_MODEL` | Optional (local development override). Explicit path to an ONNX embedding model file overriding `<SOULBEET_SONIC_DIR>/models/discogs-effnet-bsdynamic-1.onnx` | `/opt/sonic/models/discogs-effnet-bsdynamic-1.onnx` |
| `SOULBEET_PYTHON_BIN` | Optional (local development override). Explicit path to the Python 3.11+ interpreter that runs `worker.py` | `/usr/bin/python3` or `python3` on `PATH` |
| `SOULBEET_FFMPEG_BIN` | Optional (local development override). Explicit path to the `ffmpeg` binary used by the Sonic worker (also resolves sibling `ffprobe`) | `/usr/local/bin/ffmpeg` or `ffmpeg` on `PATH` |
| `MCP` | `on` or `off`, in any case, for the OAuth and `/mcp` endpoints MCP clients use; any other value turns them off and logs a warning | `on` (unset) |
| `PORT` | TCP port Soulbeet's HTTP server listens on | `9765` |
| `IP` | Bind address for Soulbeet's HTTP server | `0.0.0.0` |
| `RUST_LOG` | Log filter. Use `info,soulbeet::beets::output=debug` to log every line beets prints. A bare `soulbeet::beets::output=debug` turns off all other info logs | |

The `OIDC_*` variables for single sign-on are listed in [sso.md](sso.md#settings).

## Reverse proxy and WebSockets
<a id="reverse-proxy-and-websockets"></a>

Soulbeet uses two WebSocket endpoints for live features:

- `/api/ws/connect`: Soulbeet Connect multi-device presence and playback handoff
- `/api/downloads/updates`: real-time download progress and Acquire & Play updates

When Soulbeet runs behind HTTPS through a reverse proxy, normal HTTP pages and API calls can work while WebSockets fail (leaving Soulbeet Connect stuck offline and live download rows frozen). Make sure your proxy satisfies both requirements below:

1. **Enable WebSocket upgrade headers (`Upgrade` and `Connection`)**:
   - **Synology DSM Reverse Proxy**: Control Panel > Login Portal > Advanced > Reverse Proxy > edit your Soulbeet rule > **Custom Header** > **Create** > **WebSocket** > Save.
   - **Nginx Proxy Manager**: Edit the proxy host and toggle **WebSockets Support** on.
   - **nginx**: Set `proxy_http_version 1.1;`, `proxy_set_header Upgrade $http_upgrade;`, and `proxy_set_header Connection $connection_upgrade;` (with a `map $http_upgrade $connection_upgrade` block) on the Soulbeet `location` block (see [mcp.md](mcp.md) for a full nginx config).
   - **Caddy / Traefik**: WebSocket upgrades work out of the box.

2. **Preserve the public host for WebSocket origin checks**:
   - Forward `Host` or `X-Forwarded-Host` with your public domain (for example `soulbeet.example.com`), or set `PUBLIC_URL=https://soulbeet.example.com` on the `soulbeet` container.
   - If WebSockets still fail to connect, run `docker logs soulbeet` and look for `WebSocket upgrade rejected` (missing proxy `Upgrade`/`Connection` headers) or `Refused a Connect socket` / `Refused a download updates socket` (host mismatch or missing `PUBLIC_URL`).

## Signing in

For an account linked to Navidrome, Navidrome decides: if it rejects your credentials, the sign-in is refused. Only while Navidrome cannot be reached (or `NAVIDROME_URL` is not set) does Soulbeet check the password stored in its own database, which follows your Navidrome password after each successful Navidrome login. Accounts not linked to Navidrome sign in with their Soulbeet password. A Navidrome login only takes over an existing Soulbeet account that is already linked to Navidrome or whose Soulbeet password is the same.

Usernames are unique without regard to letter case, so `Bob` and `bob` are the same name.

## Settings in the web UI

Settings are organized into clear category tabs (URL-synced at `/settings?tab=...`) and stay synchronized across open clients via reactive real-time `DomainChanged` WebSocket invalidation:

- **Settings > General & Playback:** Appearance, **Browser Notifications** (opt-in Web Push alerts for household shares; requires HTTPS or `localhost`, and on iOS Safari requires installing Soulbeet to the Home Screen as a PWA), **Audio & Loudness** (ReplayGain volume normalization mode and preamp dB), and **Endless Playback** preferences.
- **Settings > Library & Quality:** Per-user library folder, Existing Library Import, Auto-delete, YouTube Music policy, and Deletion Checks.
- **Settings > Discovery & Taste:** Discovery rolling profiles, ListenBrainz username/token, optional Deezer recommendations, Cultural Taste DNA, and optional weather city for Moment Mixes.
- **Settings > Account & Apps:** Password / SSO link / Connect Navidrome, **Link a Device** (QR + pairing code), and Connected Apps (MCP).
- **Settings > Users & Libraries** (admin): User management and Folder Administration.
- **Settings > Connections & Backends** (admin): slskd and download source connections plus Navidrome Admin Service Account.
- **Settings > System & Health:** Plain-English **System Readiness** checklist and **Audio Analysis** (`:full` worker status and admin controls), plus admin Connection Status, Storage Health, Security Checks, and Remote Access (MCP).

### Browser Notifications (Web Push)

Under **Settings > General & Playback > Browser Notifications**, each user can opt in to native browser push alerts when another household member shares tracks or albums with them. Web Push requires serving Soulbeet over HTTPS (or `localhost` during local testing). On iOS Safari, Apple requires adding Soulbeet to the Home Screen as a PWA before push permissions can be granted.

Soulbeet automatically generates and persists a server VAPID keypair in `soulbeet.db` (private key encrypted under `SECRET_KEY`), encrypts every notification payload end-to-end (`aes128gcm`), and clears subscriptions when you turn Browser Notifications off, sign out, or reset your password. You can optionally set `VAPID_SUBJECT` (`https://...` or `mailto:...`) to override the VAPID `sub` claim sent to browser push services.

### Audio & Loudness (ReplayGain)

Under **Settings > General & Playback > Audio & Loudness**, you can configure client volume normalization using ReplayGain metadata (`Track`, `Album`, `Auto`, or `Off`) and an optional preamp offset in dB. Web and Android clients apply all four modes plus preamp dB; Desktop (`libmpv`) applies `Track`, `Album`, or `Off`. See [clients.md](clients.md) for per-client audio engine details.

### Endless user settings (`user_settings`)

Each user's Endless preferences are stored in `user_settings` and exposed in **Settings > General & Playback > Endless Playback** (as well as quick toggles in the Queue drawer / sheet and Android Settings), with changes propagating reactively to open clients:

| Setting | Description | Allowed values / Default |
| --- | --- | --- |
| `endless_enabled` | Enable or disable Endless continuous playback when your queue nears the end | `true` / `false` (default: `true`) |
| `endless_feel` | How tightly Endless stays near your session's vibe vs. branching out | `tight`, `balanced`, `adventurous` (default: `balanced`) |
| `endless_batch_size` | Number of tracks appended per Endless refill batch | `1` to `20` (default: `5`) |
| `endless_trigger_remaining` | Remaining unplayed tracks threshold that triggers the next refill | `1` to `10` (default: `2`) |
| `endless_include_discovery` | Include pending staged tracks from `Discovery/` folders in Endless picks | `true` / `false` (default: `false`, Library Only) |

### Audio Analysis admin controls (`:full` image)

In **Settings > System & Health > Audio Analysis**, admins can inspect live indexing status (`Idle`, `Indexing`, `Yielding`, `Paused`, or `Unavailable`), track counts (`analyzed_tracks`, `pending_tracks`, `failed_tracks`), active yield reason, and model name (`discogs-effnet-bsdynamic-1`), and issue control actions via `POST /api/system/sonic/control` (using Dioxus 0.7's parameter-wrapped JSON body where the outer `"action"` key is the server function parameter name):

- **Pause / Resume:** Suspend or resume background audio analysis on demand (`{"action": {"action": "pause"}}` or `{"action": {"action": "resume"}}`).
- **Rescan:** Clear cached `track_audio_features` rows and re-analyze the library (`{"action": {"action": "rescan"}}`).
- **Workers (`1` to `4`):** Adjust live worker concurrency without restarting the container (`{"action": {"action": "set_workers", "workers": 2}}`).

See [endless.md](endless.md) for details on NAS yielding, idle shutdown, and `/rest/stream` fallback.

## Download sources

Soulseek, through slskd, is always on. Every other download source is off until an admin turns it on in **Settings > Connections & Backends**, under the slskd settings; turning one on asks first. A source that is on is searched by auto-download next to Soulseek, and the status line under the search bar has a row for it. A source whose files are lossy only, YouTube Music, is searched only when no other source has a match auto-download would take.

Turning a source off stops its searches and its unfinished downloads and deletes their partial files. Downloads still waiting on it fail with "{name} is turned off in Settings > Config > Connections". Files it finished stay where they are.

### Internet Archive

Downloads original files that uploaders gave archive.org, each checked against archive.org's md5 before it is imported; see [archive.md](archive.md) for what it offers and how it behaves. It needs no account and no address. Partial files sit in `DOWNLOAD_PATH/.soulful-partial/`, so `DOWNLOAD_PATH` must be writable by Soulbeet and have room for the files being downloaded. `ARCHIVE_HOST` (`host:port`, reached over http) points it at a test double instead of archive.org; leave it unset.

### YouTube Music

Searches YouTube Music and downloads Opus audio at about 130 kbps through yt-dlp, anonymously; see [ytdlp.md](ytdlp.md). YouTube's Terms of Service forbid downloading from it: turning it on is the admin's choice. Only the `:full` image has the tools it needs; in another image it says "Not in this image: use the :full image" on its status line and downloads nothing. Each user chooses in **Settings > Library & Quality** what auto-download does when only YouTube Music has an album: never use it, ask (the default), or download automatically. Its staging files sit in `DOWNLOAD_PATH/.soulful-partial/`, like the Internet Archive's.

The paths of its tools, which the `:full` image sets up; change them only to run the helper elsewhere:

| Variable | Description | Default |
| --- | --- | --- |
| `YTDLP_PYTHON` | The Python 3.11 or later that runs the helper | `/usr/bin/python3` |
| `YTDLP_SITE_PACKAGES` | The folder that holds yt-dlp, yt-dlp-ejs and ytmusicapi, apart from beets' packages | `/opt/ytdlp/lib/python3.11/site-packages` |
| `YTDLP_DENO` | The deno that runs YouTube's player code for yt-dlp, with no permissions | `/opt/ytdlp/bin/deno` |

ffmpeg is the one on `PATH` (`/usr/local/bin/ffmpeg` in `:full`). A relative path in one of these variables, or in `DOWNLOAD_PATH`, is read from the folder Soulbeet was started in.

### NetEase (GD Studio)

Downloads NetEase's files through GD Studio's public API, each checked against the size GD Studio gives and the MD5 NetEase names it by, then tagged with the track you asked for; see [gdstudio.md](gdstudio.md). GD Studio's API page forbids downloading; read that page before you turn this on. It needs no account and no address. Soulbeet sends the API at most 45 calls in 5 minutes for every user together. The container needs outbound https to `music-api.gdstudio.xyz` and to NetEase's file servers (`*.music.126.net`). Partial files sit in `DOWNLOAD_PATH/.soulful-partial/`, as for the Internet Archive. `GDSTUDIO_HOST` (`host:port`, reached over http) points it at a test double instead of GD Studio; leave it unset.

### Direct Connect

Searches the Direct Connect hubs an AirDC++ Web Client you run is connected to, and has it download the files, each checked by AirDC++ against its TTH before it is imported; see [direct-connect.md](direct-connect.md) for setting AirDC++ up. Under its switch, give the AirDC++ address (for example `http://airdcpp:5600`, with no user name or password in it; `http://` only on a private container network or the same machine, since the password goes with every request, `https://` to reach another host), the web user Soulbeet signs in as and its password, then **Save Direct Connect**. The password is stored encrypted under `SECRET_KEY` and never shown again; saving with the password field empty keeps it. **Check AirDC++** shows what Soulbeet sees of it. AirDC++ must save into the same folder as `DOWNLOAD_PATH`.

How a download source plugs in is in [download-backends.md](download-backends.md).
