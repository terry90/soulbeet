# Configuration

This page covers the ready-to-run `compose.yaml` defaults, the environment variables Soulbeet reads, and the settings kept in the web UI.

## Ready-to-run `compose.yaml` defaults

Running `docker compose up -d` with the root `compose.yaml` launches `soulbeet`, `navidrome`, and `slskd` pre-wired together. Copy `.env.example` to `.env` if you want to customize host paths (`MUSIC_DIR`, `DOWNLOADS_DIR`), exposed ports, or `SOULBEET_TAG`.

-   **Auto-generated `SECRET_KEY`**: you do not need to generate or pass `SECRET_KEY` manually. On first start, Soulbeet generates a random key and saves it to `/data/secret.key` inside `./soulbeet-data`. Back up `/data/secret.key` together with `soulbeet.db`.
-   **Baked-in `/app/beets_config.yaml`**: you do not need to extract or mount a `beets_config.yaml` file. Each image tier ships its own preconfigured `/app/beets_config.yaml` with the tier's plugins already enabled. Set `BEETS_CONFIG_OVERLAY` to override individual settings on top of the tier defaults, or `BEETS_CONFIG` to replace the shipped file completely.
-   **Single-folder-per-user layout**: each user gets a single personal music folder under `/music/<username>` (for example `/music/admin`, `/music/alice`), created automatically on setup or first sign-in. Each personal folder has its own beets library database under `/data/beets-libraries/` and its own dedicated Navidrome library.
-   **Why `ND_MUSICFOLDER=/music/_default`**: Navidrome's default library (Library ID 1) should point to an empty sibling folder (`/music/_default`) rather than `/music`. Soulbeet provisions a separate Navidrome library per user (`/music/alice`, `/music/bob`). When users share tracks or albums via CoW reflinks or filesystem hardlinks, keeping Library 1 on `/music/_default` ensures Navidrome never scans `/music` as an overlapping parent library and never shows duplicate tracks for shared items.
-   <a id="multi-user-navidrome-admin-service-account"></a>**Multi-user households** should use a separate Navidrome admin service account for Soulbeet. Navidrome admins can see every library. Use ordinary accounts for listening and rating so each person sees only their own library. In **Settings > Connections**, add the service account for library setup, scans and household deletion checks. You can also set `NAVIDROME_ADMIN_USER` and `NAVIDROME_ADMIN_PASSWORD` on first start. A single listener with a linked admin account can use that account instead.

## Environment variables

| Variable | Description | Default |
|----------|-------------|---------|
| `DATABASE_URL` | Connection string for SQLite. The folder of the database file also holds `secret.key` and `beets-libraries`, the beets library database of each music folder (see [Library databases](beets.md#library-databases)). Keep it on a local disk: SQLite cannot lock files on most network shares | `sqlite:soulbeet.db` |
| `DOWNLOAD_PATH` | Path where slskd saves downloads | `/downloads` |
| `SECRET_KEY` | Signs sessions and encrypts stored Navidrome passwords and the Web Push VAPID private key. Soulbeet generates `secret.key` beside the database unless you supply at least 32 bytes (for example via `openssl rand -hex 32`). A shorter value triggers a warning in **Settings > System**. Losing or changing the key ends all sessions and invalidates stored passwords. Reconnect Navidrome in **Settings > Account** or sign in with its password. The new VAPID keypair requires each browser to enable alerts again. | generated |
| `SLSKD_URL` | Optional initial slskd server URL (for example `http://slskd:5030`). When no slskd URL is saved in the database yet, Soulbeet seeds this value on startup so fresh stacks work without manual first-run wiring | |
| `SLSKD_API_KEY` | Optional initial slskd API key seeded alongside `SLSKD_URL` on first startup when no slskd config exists in the database yet | |
| `SLSKD_SEARCH_INACTIVITY_SECS` | Optional. Seconds a Soulseek search waits after the last peer response before it ends. By default Soulbeet uses `15` seconds on the initial pass and automatically runs one patient retry (doubling the window up to `45` seconds, i.e. `30` seconds at the default) if fast peers return only filtered results, so most setups do not need to change this. Raise it when your network or VPN consistently receives late peer replies, keeping in mind higher values slow down interactive searches, background Discovery runs, and may cause MCP `find_sources` (45 s inline wait) to return `pending`. Whole seconds from `5` to `45`: non-negative values outside the range clamp at startup with a warning, and negative or non-integer values warn and fall back to the default | `15` |
| `NAVIDROME_URL` | Your Navidrome server URL. Optional: without it you log in with local accounts, and discovery playlists, rating sync and one-star deletion are unavailable | |
| `NAVIDROME_ADMIN_USER` | Optional. Seeds a dedicated Navidrome admin service account username on first start (when none is saved in the database yet) for multi-user households where human listeners are non-admins in Navidrome. Still editable in **Settings > Connections** | |
| `NAVIDROME_ADMIN_PASSWORD` | Optional. Password seeded alongside `NAVIDROME_ADMIN_USER` on first start (stored encrypted under `SECRET_KEY` and never returned by the API) | |
| `NAVIDROME_PUBLIC_URL` | Optional direct Navidrome address for clients using Navidrome credentials. Include any path prefix. Leave it unset to use Soulbeet’s built-in proxy. Accounts using a trusted user header always use that proxy. See [client connections](clients.md#navidrome-url-built-in-proxy-and-cors). | |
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
| `SOULBEET_SONIC_WORKERS` | Optional (`:full` image only). Number of concurrent low-priority Python/ONNX workers (`worker.py` sets `os.nice(15)` in-process so low priority applies inside the distroless `:full` container too) used for background local audio analysis (`1` to `4`). Also adjustable live in **Settings > System > Audio Analysis** | `1` |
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
   - The web page's saves follow the same rule when the browser is on plain http. If they answer 403 with `Cross-origin requests are not allowed.`, look for `Refused POST` in the log: it names the page's address and the one the request reached. Over https the browser reports the page's origin itself, so no proxy setting is needed.

## Signing in

For an account linked to Navidrome, Navidrome decides: if it rejects your credentials, the sign-in is refused. Only while Navidrome cannot be reached or gives no answer within 8 seconds (or `NAVIDROME_URL` is not set) does Soulbeet check the password stored in its own database, which follows your Navidrome password after each successful Navidrome login. Accounts not linked to Navidrome sign in with their Soulbeet password.

If Navidrome gives no answer and the stored password does not match either, Soulbeet cannot tell whether the password is right. It then answers with status 503 and says that it couldn't sign you in right now, instead of calling the password wrong. Every username gets this answer, known or not, so it tells nothing about accounts. The attempt still counts towards the limit on failed sign-ins.

A Navidrome login only takes over an existing Soulbeet account that is already linked to Navidrome or whose Soulbeet password is the same.

Usernames are unique without regard to letter case, so `Bob` and `bob` are the same name.

## Settings in the web UI

On the web, search Settings or open one of five sections. You can bookmark a section or jump straight to a control such as `/settings?tab=advanced&focus=history`. In **Advanced**, use **Show changed settings** to find adjustments. **Restore defaults** lets you review volume or queue changes before applying them. It leaves listening history, deletion and download preferences alone.

| Section | What you can change | Where it applies |
| --- | --- | --- |
| General | Language, theme, shared music alerts, volume, continuous playback and music variety | Language and queue choices follow your account. Theme, alerts and volume stay in this browser. |
| My Library | Music folder, imports, download quality, incoming shares, ratings from other apps and one-star deletion | Your library on the server |
| Discovery | [Mix names, sizes and days to review](discovery.md#soulbeet-configuration), live recordings, connected services, region, languages and weather | Your account |
| Account | Password, single sign-on, Navidrome login, device pairing and connected apps. Check **Service status** here too. | Your account |
| Advanced | [Listening history](clients.md#discovery-previews-in-listening-history), volume, queue and radio, and [ratings from other apps](discovery.md#ratings-from-other-apps) | Volume stays in this browser. Other choices follow your account. |

In General and in Advanced, **This browser** and **Your account** stand above the playback choices they belong to. The desktop app and Android say **This device** instead. Without a Soulbeet server, the desktop app and Android keep the queue choices on the device too.

Administrators also have **Users & Libraries** for accounts and folders, **Connections** for download sources and the Navidrome service account, and **System** for service status, audio analysis, storage, security and remote access. Under **Household users**, **Add user** makes an account, and **Manage** next to a person changes the role, sets a new password, unlinks single sign-on or deletes the account. A new password and unlinking sign the person out everywhere. Deleting an account asks first and keeps the music in its folders. You cannot delete the account you are signed in with, and one admin always remains.

**New accounts** accept shared music and start with [Discovery](discovery.md#soulbeet-configuration) and [automatic quality upgrades](discovery.md#automatic-quality-upgrades) on. Both can download files in the background. Ratings from other apps, one-star deletion and preview history start off. Upgrading keeps existing choices.

### Browser Notifications (Web Push)

Turn on **Shared music alerts** under **Settings > General > Notifications**. The browser asks for permission then, and the switch shows on once this browser really gets alerts for your account. If the browser blocks them, allow notifications for the site in the browser's settings and choose **Check again**. Web Push requires HTTPS or `localhost`. On iOS, add Soulbeet to the Home Screen first.

Soulbeet automatically generates and persists a server VAPID keypair in `soulbeet.db` (private key encrypted under `SECRET_KEY`), encrypts every notification payload end-to-end (`aes128gcm`), and clears subscriptions when you turn Browser Notifications off, sign out, or reset your password. You can optionally set `VAPID_SUBJECT` (`https://...` or `mailto:...`) to override the VAPID `sub` claim sent to browser push services.

### Audio & Loudness (ReplayGain)

**Keep volume consistent** in **Settings > General** levels playback by song by default. Choose a method in **Advanced > Volume**. Web and Android also offer automatic selection and an adjustment in dB. Desktop supports leveling by song or album. See [Clients](clients.md).

### Endless user settings (`user_settings`)

Change **Keep playing when the queue ends** and **Music variety** in **General** or the queue. Open **Advanced > Queue and radio** for timing and Discovery previews. These are account preferences. The **Familiar** variety is stored as `tight`.

| Setting | Description | Allowed values / Default |
| --- | --- | --- |
| `endless_enabled` | Enable or disable Endless continuous playback when your queue nears the end | `true` / `false` (default: `true`) |
| `endless_feel` | How tightly Endless stays near your session's vibe vs. branching out | `tight`, `balanced`, `adventurous` (default: `balanced`) |
| `endless_batch_size` | Number of tracks appended per Endless refill batch | `1` to `20` (default: `5`) |
| `endless_trigger_remaining` | Remaining unplayed tracks threshold that triggers the next refill | `1` to `10` (default: `2`) |
| `endless_include_discovery` | Include pending staged tracks from `Discovery/` folders in Endless picks | `true` / `false` (default: `false`, Library Only) |

### Audio Analysis admin controls (`:full` image)

In **Settings > System > Audio Analysis**, admins can inspect live indexing status (`Idle`, `Indexing`, `Yielding`, `Paused`, or `Unavailable`), track counts (`analyzed_tracks`, `pending_tracks`, `failed_tracks`), active yield reason, and model name (`discogs-effnet-bsdynamic-1`), and issue control actions via `POST /api/system/sonic/control` (using Dioxus 0.7's parameter-wrapped JSON body where the outer `"action"` key is the server function parameter name).

- **Pause / Resume:** Suspend or resume background audio analysis on demand (`{"action": {"action": "pause"}}` or `{"action": {"action": "resume"}}`).
- **Rescan:** Clear cached `track_audio_features` rows and re-analyze the library (`{"action": {"action": "rescan"}}`).
- **Workers (`1` to `4`):** Adjust live worker concurrency without restarting the container (`{"action": {"action": "set_workers", "workers": 2}}`).

See [endless.md](endless.md) for details on NAS yielding, idle shutdown, and `/rest/stream` fallback.

## Download sources

Soulseek through slskd is always on. Administrators can enable other sources under **Settings > Connections** after reviewing the confirmation. Each active source appears in the status list under the search bar. Automatic downloads check standard-only sources such as YouTube Music when other sources have no suitable match.

Turning a source off stops its searches and its unfinished downloads and deletes their partial files. Downloads still waiting on it fail with "{name} is turned off in Settings > Connections". Files it finished stay where they are.

### Internet Archive

Downloads original files that uploaders gave archive.org, each checked against archive.org's md5 before it is imported; see [archive.md](archive.md) for what it offers and how it behaves. It needs no account and no address. Partial files sit in `DOWNLOAD_PATH/.soulful-partial/`, so `DOWNLOAD_PATH` must be writable by Soulbeet and have room for the files being downloaded. `ARCHIVE_HOST` (`host:port`, reached over http) points it at a test double instead of archive.org; leave it unset.

### YouTube Music

YouTube Music provides Opus audio at about 130 kbps through yt-dlp. Only the `:full` image includes the required tools. Review the [source details and restrictions](ytdlp.md) before enabling it. Set the standard-quality fallback in **Settings > My Library > Download quality**. The default asks before an automatic download uses this source. Quick play can still choose it immediately. Staging uses `DOWNLOAD_PATH/.soulful-partial/`.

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
