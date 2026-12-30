# Configuration

This page covers the ready-to-run `compose.yaml` defaults, the environment variables Soulbeet reads, and the settings kept in the web UI.

## Ready-to-run `compose.yaml` defaults

Run `docker compose up -d` with the [supplied Compose file](../compose.yaml). It starts Soulbeet Full, Navidrome and slskd. No `.env` file is required. To change the defaults, copy [`.env.example`](../.env.example) to `.env` before starting.

On a **fresh install**, open [Soulbeet](http://localhost:9765) before giving others access. Choose your username and password. The first account administers Soulbeet. Setup links your music library and prepares slskd automatically. Then choose [download sources](#download-sources) for the server or **Use my own files**. If the music server is still starting, try again with the same details. The first owner’s folder must be new or empty. [Import existing music](../README.md#bringing-an-existing-music-library) after creating your account. [Existing installations](upgrading.md#bundled-setup) keep their accounts.

- <a id="multi-user-navidrome-admin-service-account"></a>**Navidrome accounts.** Setup creates the `soulbeet-service` admin account for scans and library management and links a regular listener to your Soulbeet account. Navidrome admins can see every library. If you run Navidrome separately, add a dedicated admin in **Settings > Connections** or set `NAVIDROME_ADMIN_USER` and `NAVIDROME_ADMIN_PASSWORD` on first start. A single listener with a linked admin account can use that account instead.
- **Music and downloads.** Each listener has a personal folder under `MUSIC_DIR` (default `./music`), a Navidrome library and a beets database in `/data/beets-libraries/`. Keep `ND_MUSICFOLDER=/music/_default` empty so Navidrome's default library never scans personal folders twice. Mount the same music root at `/music` in Soulbeet and Navidrome. Keep `DOWNLOADS_DIR` (default `./downloads`) separate. Soulbeet sees it at `/downloads` and slskd at `/app/downloads`.
- **Persistent data.** Keep `./soulbeet-data` on a local disk for SQLite. Back up this directory with Soulbeet stopped. Protect `soulbeet.db`, the generated `secret.key` and `service-config`, which holds service credentials and the Soulseek password in plain text. Preserve `./navidrome-data` and `./slskd-data` alongside it.
- **Network access.** Open Soulbeet on `SOULBEET_PORT` (default `9765`). The service interfaces bind to `BIND_HOST` (default `127.0.0.1`). Only the [Soulseek peer port](#soulseek) needs inbound access from peers.
- **Beets.** Each image ships a complete `/app/beets_config.yaml`. Use `BEETS_CONFIG_OVERLAY` to change individual settings or `BEETS_CONFIG` to replace the file.

Navidrome 0.66 hides library folders from regular listeners. Library checks and Discovery still read songs through each listener’s account. For file operations, Soulbeet can look up the folder for each library ID using the Navidrome admin service account. If you only use the default library, you can also set `NAVIDROME_MUSIC_PATH` to its exact location in Soulbeet. Soulbeet leaves files alone when it can’t verify their location.

## Environment variables

| Variable | Description | Default |
|----------|-------------|---------|
| `DATABASE_URL` | Connection string for SQLite. The folder of the database file also holds `secret.key` and `beets-libraries`, the beets library database of each music folder (see [Library databases](beets.md#library-databases)). Keep it on a local disk: SQLite cannot lock files on most network shares | `sqlite:soulbeet.db` |
| `DOWNLOAD_PATH` | Path where slskd saves downloads | `/downloads` |
| `SECRET_KEY` | Signs sessions and encrypts stored Navidrome passwords and the Web Push VAPID private key. Soulbeet generates `secret.key` beside the database unless you supply at least 32 bytes (for example via `openssl rand -hex 32`). A shorter value triggers a warning in **Settings > System**. Losing or changing the key ends all sessions and invalidates stored passwords. Reconnect Navidrome in **Settings > Account** or sign in with its password. The new VAPID keypair requires each browser to enable alerts again. | generated |
| `SOULBEET_BUNDLED` | Set by the supplied Compose stack for first-run setup. Leave unset when running your own services. | off |
| `SLSKD_URL` | Initial URL for an external slskd, saved only if the connection has not already been set up. Leave unset for bundled setup. | |
| `SLSKD_API_KEY` | Initial API key for the external slskd at `SLSKD_URL`. Bundled setup generates its own key. | |
| `SLSKD_SEARCH_INACTIVITY_SECS` | Optional. Seconds a Soulseek search waits after the last peer response before it ends. By default Soulbeet uses `15` seconds on the initial pass and automatically runs one patient retry (doubling the window up to `45` seconds, i.e. `30` seconds at the default) if fast peers return only filtered results, so most setups do not need to change this. Raise it when your network or VPN consistently receives late peer replies, keeping in mind higher values slow down interactive searches, background Discovery runs, and may cause MCP `find_sources` (45 s inline wait) to return `pending`. Whole seconds from `5` to `45`: non-negative values outside the range clamp at startup with a warning, and negative or non-integer values warn and fall back to the default | `15` |
| `NAVIDROME_URL` | Your Navidrome server URL. Optional: without it you log in with local accounts, and discovery playlists, rating sync and one-star deletion are unavailable | |
| `NAVIDROME_ADMIN_USER` | Optional. Seeds a dedicated Navidrome admin service account username on first start (when none is saved in the database yet) for multi-user households where human listeners are non-admins in Navidrome. Still editable in **Settings > Connections** | |
| `NAVIDROME_ADMIN_PASSWORD` | Optional. Password seeded alongside `NAVIDROME_ADMIN_USER` on first start (stored encrypted under `SECRET_KEY` and never returned by the API) | |
| `NAVIDROME_PUBLIC_URL` | Optional direct Navidrome address for clients using Navidrome credentials. Include any path prefix. Leave it unset to use Soulbeet’s built-in proxy. Accounts using a trusted user header always use that proxy. See [client connections](clients.md#navidrome-url-built-in-proxy-and-cors). | |
| `NAVIDROME_MUSIC_PATH` | Optional. Where Soulbeet sees the root of Navidrome's default library. Set it when Soulbeet mounts that library at another path than Navidrome does (e.g. Navidrome at `/music`, Soulbeet at `/media/music`). Deletion checks, rating sync and MCP tools use it to find songs on disk. Soulbeet can also learn folder mappings from imported files when Navidrome supplies the library path | |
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
| `CATALOG_DIR` | Optional. Folder of the [music catalog](#music-catalog). Point it at another disk when the one with the database is small. In Docker, mount a volume there. Use a local disk, and a folder that Soulbeet has for itself. Album covers of search results are kept in `covers` inside it, at most 1 GB, and the ones shown least recently make room. See [how much space to plan](#music-catalog) | `catalog` next to the database |
| `CATALOG_MANIFEST_URL` | Optional. Web address of the `manifest.json` of the music catalog. Set it to use a catalog you host yourself. The signature (`manifest.json.sig`) and the parts must lie next to it | the catalog published with Soulbeet |
| `CATALOG_PUBLIC_KEY` | Optional. Ed25519 public key in base64 (32 bytes) that signed your own catalog. Soulbeet trusts it besides its own keys | |
| `COVERART_HOST` | Optional. `host:port`, reached over http, of a test double for the Cover Art Archive. Leave unset to use the Cover Art Archive | `coverartarchive.org` |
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
   - If WebSockets still fail to connect, run `docker compose logs soulbeet` and look for `WebSocket upgrade rejected` (missing proxy `Upgrade`/`Connection` headers) or `Refused a Connect socket` / `Refused a download updates socket` (host mismatch or missing `PUBLIC_URL`).
   - When the browser omits `Sec-Fetch-Site`, as it can on a local HTTP connection, Soulbeet also checks the origin of changes made with a session cookie. If saving returns 403 with `Cross-origin requests are not allowed.`, check the server log for `Refused POST` and verify the host your proxy forwards.

## Signing in

Fresh bundled servers ask you to create the first account. If you run Soulbeet separately and start with the seeded `admin` account, sign in with `admin` as the initial password and change it immediately. Use **Settings > Account** to link your own Navidrome login and **Settings > Connections** for server credentials.

For an account linked to Navidrome, Navidrome decides: if it rejects your credentials, the sign-in is refused. Only while Navidrome cannot be reached or gives no answer within 8 seconds (or `NAVIDROME_URL` is not set) does Soulbeet check the password stored in its own database, which follows your Navidrome password after each successful Navidrome login. Accounts not linked to Navidrome sign in with their Soulbeet password.

If Navidrome gives no answer and the stored password does not match either, Soulbeet cannot tell whether the password is right. It then answers with status 503 and says that it couldn't sign you in right now, instead of calling the password wrong. Every username gets this answer, known or not, so it tells nothing about accounts. The attempt still counts towards the limit on failed sign-ins.

A Navidrome login only takes over an existing Soulbeet account that is already linked to Navidrome or whose Soulbeet password is the same.

Usernames are unique without regard to letter case, so `Bob` and `bob` are the same name.

## Settings in the web UI

On the web, search Settings or open one of five sections. You can bookmark a section or jump straight to a control such as `/settings?tab=advanced&focus=history`. In **Advanced**, use **Show changed settings** to find adjustments. **Restore defaults** lets you review volume or queue changes before applying them. It leaves listening history, deletion and download preferences alone.

| Section | What you can change | Where it applies |
| --- | --- | --- |
| General | Language, theme, shared music alerts, volume, continuous playback and music variety | Language and queue choices follow your account. Theme, alerts and volume stay in this browser. |
| My Library | Music folder, imports, download quality, incoming shares, [lyric timing lookups](clients.md#lyrics), ratings from other apps and one-star deletion | Your library on the server |
| Discovery | [Mix names, sizes and days to review](discovery.md#soulbeet-configuration), live recordings, connected services, region, languages and weather | Your account |
| Account | Password, single sign-on, Navidrome login, device pairing and connected apps. Check **Service status** here too. | Your account |
| Advanced | [Listening history](clients.md#discovery-previews-in-listening-history), volume, queue and radio, and [ratings from other apps](discovery.md#ratings-from-other-apps) | Volume stays in this browser. Other choices follow your account. |

In General and in Advanced, **This browser** and **Your account** stand above the playback choices they belong to. The desktop app and Android say **This device** instead. Without a Soulbeet server, the desktop app and Android keep the queue choices on the device too.

Administrators also have **Users & Libraries** for accounts and folders, **Connections** for download sources and the Navidrome service account, and **System** for service status, the [music catalog](#music-catalog), audio analysis, storage, security and remote access. Under **Household users**, **Add user** makes an account, and **Manage** next to a person changes the role, sets a new password, unlinks single sign-on or deletes the account. A new password and unlinking sign the person out everywhere. Deleting an account asks first and keeps the music in its folders. You cannot delete the account you are signed in with, and one admin always remains.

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

### Music catalog

A server can keep its own copy of the music listings, so that searches for new music are quicker and work while online services are down. Albums and artists open from it too. What it does not have is looked up on MusicBrainz, one request a second for the whole server. It is off until an administrator installs it, and nothing about it is requested before that.

In **Settings > System > Music catalog**, choose **See what it needs**. Soulbeet shows the download size, the space needed and the free space on the disk that holds the catalog, then **Install** starts the download. You can leave the page. If the connection drops, Soulbeet tries again for a few minutes and then once a day, and goes on where it stopped. After a restart of the server it goes on at once. **Dismiss** gives up and deletes what was downloaded.

- **Space.** The catalog of December 2026 takes 8.7 GB. An update is stored next to the catalog in use and replaces it only after every check has passed, so an update needs two copies for a while. Plan **about 20.5 GB** for the catalog: two copies (17.5 GB), album covers (at most 1 GB) and the 2 GB that Soulbeet keeps free. Between updates it takes about 10 GB with covers. There are never three copies. The first installation alone needs about 11 GB, but then later updates may not fit.

  | | Disk space |
  | --- | --- |
  | One copy, between updates | 8.7 GB |
  | Album covers of search results | up to 1 GB |
  | Second copy, during an update and for a week after it | 8.7 GB |
  | Kept free | 2 GB |

  Your music, downloads, backups and the rest of the server come on top. A download stops before less than 2 GB are free, and album covers take no more space from then on.
- **Updates.** Soulbeet looks for a new catalog once a day and installs it. Each update downloads the whole catalog. Turn off **Update automatically** to decide yourself. If an update fails, searches keep using the installed catalog, the panel says why and Soulbeet tries again the next day.
- **Going back.** **Use the version from** switches to the other copy on the disk. It is offered for a week after an update. Then the other copy is deleted, since a problem shows within days and the space is worth more. Automatic updates leave your choice alone until something newer than both is published.
- **Removing.** **Remove** deletes both copies. Album covers stay, since searches show them without the catalog too.
- **Another disk.** When the disk with the catalog was not connected at the start, searches use online services. Connect it and choose **Check again**, or wait for the daily check. In Docker, restart the container. To move the catalog, stop Soulbeet, move the folder and set `CATALOG_DIR`.

The folder can be left out of backups, since the catalog can be downloaded again. Every download is checked against a signature. To host your own catalog, set `CATALOG_MANIFEST_URL` and `CATALOG_PUBLIC_KEY`. An address with `http://` works on your network, but redirects are followed only to `https://` addresses.

Scripts of an administrator can read `GET /api/system/catalog` and send `POST /api/system/catalog/control` with `{"action": "check"}`, `"install"`, `"cancel"`, `"go_back"`, `"remove"` or `{"action": {"update_itself": false}}`.

### Audio Analysis admin controls (`:full` image)

In **Settings > System > Audio Analysis**, admins can inspect live indexing status (`Idle`, `Indexing`, `Yielding`, `Paused`, or `Unavailable`), track counts (`analyzed_tracks`, `pending_tracks`, `failed_tracks`), active yield reason, and model name (`discogs-effnet-bsdynamic-1`), and issue control actions via `POST /api/system/sonic/control` (using Dioxus 0.7's parameter-wrapped JSON body where the outer `"action"` key is the server function parameter name).

- **Pause / Resume:** Suspend or resume background audio analysis on demand (`{"action": {"action": "pause"}}` or `{"action": {"action": "resume"}}`).
- **Rescan:** Clear cached `track_audio_features` rows and re-analyze the library (`{"action": {"action": "rescan"}}`).
- **Workers (`1` to `4`):** Adjust live worker concurrency without restarting the container (`{"action": {"action": "set_workers", "workers": 2}}`).

See [endless.md](endless.md) for details on NAS yielding, idle shutdown, and `/rest/stream` fallback.

## Download sources

On a fresh bundled server, the first owner chooses sources for everyone. Choose **Use my own files** to leave all download sources off. You can return to **Settings > Connections > Manage music sources** even if you already have music. Internet Archive needs no account. Under **More sources**, review the restrictions before enabling YouTube Music (Full only) or NetEase through GD Studio. [Direct Connect](direct-connect.md#bundled-setup) needs an optional service.

Each enabled source appears in the status list under the search bar. Automatic downloads check standard-only sources such as YouTube Music when other sources have no suitable match. Turning off Soulseek disconnects slskd and withdraws your share. Its queue and partial files can remain on disk. Turning off other sources cancels their unfinished downloads and removes partial files. Finished files stay where they are.

### Soulseek

All listeners use the same Soulseek login. Peers can see the public nickname and the server's IP address, even when you keep your music private.

- **New to Soulseek** lets you choose an unused public nickname. Enter a separate password or select **Generate password**. Save it before connecting, because Soulseek has no password reset. If the nickname is taken, choose another.
- **I have an account** takes your existing nickname and password. Using one login on two devices may disconnect the other device.

**Share my music on Soulseek** is off by default. Turn it on only if you have permission to share the music in your library. Anyone on Soulseek can browse and download your songs, including future additions. Only audio in your personal folder is eligible. Hidden files, symbolic links, downloads in progress, Discovery previews and other listeners' folders stay private. Check the shared song count in **Manage music sources**. An empty library can show zero until songs are added.

When you choose **Change login**, sharing starts unchecked for the new account. Saving a different nickname withdraws the old share even if the new sign-in fails. You can keep using the previous login and choose whether to share again. If another tab changed your login or sharing, review the updated settings before saving.

Soulbeet publishes hard links in `/music/.soulbeet-public`, mounted read-only in slskd. Keep this reserved folder on the same filesystem as the owner's music and leave it to Soulbeet. Soulbeet checks for library changes after imports and every ten minutes while sharing is on. For immediate removal, turn sharing off before moving or deleting files outside Soulbeet. Turning sharing off removes the public links and leaves the original songs in your library. It cannot recall copies peers already downloaded.

Compose publishes TCP port `50300` for inbound peer connections. Change `SLSKD_PEER_PORT` in `.env` if needed. If your router or VPN blocks incoming connections, some peers may be unable to reach you. Forward the configured TCP port to the Docker host if your network supports it. Keep the slskd web interface (`SLSKD_PORT`, default `5030`) private.

MCP source searches and automatic FLAC upgrades require Soulseek. Turning it off pauses queued upgrades.

For **external slskd** installations, enter the URL and API key under **Settings > Connections**. Manage your Soulseek login and shared folders directly in slskd.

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

Soulbeet searches hubs through AirDC++ Web Client. AirDC++ checks each file against its TTH before import. On AMD64, use the [optional Compose profile](direct-connect.md#bundled-setup) and enter a nickname and hub in source setup.

If you [run your own AirDC++](direct-connect.md#setting-up-airdc), enter its address, web user and password under **Settings > Connections > Direct Connect**. Choose **Save Direct Connect**, then **Check AirDC++**. Use HTTPS between hosts. The password is stored encrypted under `SECRET_KEY`. Saving with the password field empty keeps it. AirDC++ must save into the same folder as `DOWNLOAD_PATH`.

How a download source plugs in is in [download-backends.md](download-backends.md).
