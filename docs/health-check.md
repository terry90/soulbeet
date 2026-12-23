# Health Check, Service status & Library Care

This page covers container health probes (`/healthz`), Soulbeet's plain-English **Service status** checklist, **Library Care Studio**, and `:full` local audio analysis diagnostics.

## Container probe (`/healthz`)

`GET /healthz` answers `200 ok` while Soulbeet serves requests and its database answers a query within 2 seconds, and `503 unavailable` otherwise. It needs no sign-in and checks neither slskd nor Navidrome (for authenticated diagnostics, see **Service status** below or `GET /api/system/health`). Use the port you set in `PORT` if it is not `9765`.

### Docker Compose

The image has no shell, `curl`, or `wget`, so a Docker health check makes the request with the image's Python, which exits with an error on a `503` or no answer. The shipped `compose.yaml` (and `docker-compose.dev.yml`) already includes this `healthcheck` block on the `soulbeet` service; copy it if you write a custom Compose file:

```yaml
    healthcheck:
      test: ["CMD", "/usr/bin/python3", "-c", "import urllib.request; urllib.request.urlopen('http://127.0.0.1:9765/healthz', timeout=5)"]
      interval: 30s
      timeout: 10s
      retries: 3
      start_period: 1m
```

### Kubernetes

Probe it over HTTP:

```yaml
startupProbe:
  httpGet:
    path: /healthz
    port: 9765
  periodSeconds: 5
  failureThreshold: 60 # up to 5 minutes for the first start
livenessProbe:
  httpGet:
    path: /healthz
    port: 9765
  periodSeconds: 30
  timeoutSeconds: 5
  failureThreshold: 3
readinessProbe:
  httpGet:
    path: /healthz
    port: 9765
  periodSeconds: 10
  timeoutSeconds: 5
```

## Service status

Open **Settings > Account > Service status** to check why playback, downloads or imports are unavailable. The web app reads `GET /api/system/readiness`. The line below the checklist lists each service with its state.

- **Clear severities (`Ready`, `Optional`, `Attention`, `ActionNeeded`):** Optional capabilities (such as optional download sources or `:full` audio analysis on lean tiers) never falsely degrade your overall health status.
- **Actionable guidance:** Each item explains what works, what is affected, and how to fix it, with direct links to the relevant Settings tab. Admin-only technical details are surfaced strictly to admin accounts.
- **No `ReportRealPath` needed:** Soulbeet resolves track files directly from Navidrome's native API and library folder roots (learned automatically from imports or configured via `NAVIDROME_MUSIC_PATH`), so you never need to toggle `ReportRealPath` in Navidrome.

Admins also see **Connection Status**, **Storage Health**, **Security Checks**, and **Remote Access (MCP)** in **Settings > System**.

## Library Care Studio

Open **Library > Library Care** (`/library?tab=care`) to audit and maintain your personal library directly from the Studio UI, strictly scoped to your own library folders:

- **Missing artwork & lyrics:** The page shows how many albums have no cover and how many songs have no lyrics (`POST /api/library-care/audit`). **Find & add** looks both up online in the background and only adds what is missing: a file that exists, or appears during the lookup, is kept. One run looks at up to 100 songs. Songs that no run has tried come first, then those whose last try is the longest ago, whether it found nothing or failed. This order is forgotten when Soulbeet restarts. Progress is shared by every open client, and **Stop** keeps what was added (`POST /api/library-care/backfill/start`, `GET /api/library-care/backfill/status`, `POST /api/library-care/backfill/cancel`). `POST /api/library-care/backfill/preview` still looks up the first 25 songs of a run without writing.
- **Replace existing files:** In the menu of the same box. Soulbeet lists the exact covers and lyrics files (`POST /api/library-care/replace/review`), you tick the ones to replace, and only those are replaced (`POST /api/library-care/replace/start`). A cover in the list shows the file itself (`GET /api/library-care/replace/file/{review_id}/{file_id}`). One review holds up to 2,000 files, and `offset` starts the next one after them. A cover beside songs of several albums is not offered, because it belongs to more than one of them. A review belongs to one account, lasts 10 minutes and works once. Right before each file is replaced, Soulbeet checks your folder and the file again and keeps every file that changed since the review. It also keeps a file that is better than what was found: a cover with more pixels, lyrics when the new ones have fewer than four fifths of their timed lines or words (so a translation under each line stays), and a file it cannot read, such as a HEIC picture or lyrics in an old Windows encoding. Lyrics saved as UTF-16 are read like Navidrome reads them. The new file takes the old one's place in one step, which needs a file system that can swap two files (ext4, XFS, Btrfs and ZFS 2.2 or newer can). Many network shares cannot: files there are left out of the list, and `unsupported` in the answer counts them. If another program saves the file at the very moment of the swap, that version is kept: under its name, or beside it in a file starting with `soulbeet-kept-` when the name cannot be given back. If Soulbeet is cut off while it writes, its hidden unfinished file is removed by a later run after a day. `overwrite` on the other endpoints never replaces anything.
- **Duplicate Cleanup with Household Safety:** Review duplicate track groups (`GET /api/library-care/duplicates`) and preview deletions (`POST /api/library-care/duplicates/preview-delete`) before executing (`POST /api/library-care/duplicates/execute-delete`). Every deletion passes Soulbeet's live 6-rule Multi-Listener Delete Guard so any track that another household listener rated above 1 star or has in their favorites or a playlist is protected.
- **Low-Bitrate Lossless Upgrades:** Filter lossy tracks by format and bitrate (`POST /api/library-care/low-bitrate`), see verified match eligibility and active upgrade status, and queue archival lossless FLAC replacements.
- **Track Inspector & Safe In-Place Retag / Rematch:** Inspect track metadata, library folders, sidecars, and household visibility (`GET /api/library-care/inspect/{song_id}`), then apply direct tag edits or MusicBrainz rematching (`POST /api/library-care/retag`) with dry-run preview. Shared hardlinked files are automatically detached via copy-on-write before writing tags, and in-place retagging preserves Navidrome song IDs and playlist memberships.

## Audio Analysis Runtime Diagnostics (`:full` image)

At startup, Soulbeet probes `/opt/sonic` (or the directory set in `SOULBEET_SONIC_DIR`) for `worker.py`, `models/discogs-effnet-bsdynamic-1.onnx` (and its 11 Essentia semantic/moodtheme heads), Python `site-packages`, `python3`, and `ffmpeg`:

- **Client capability flag (`ServerCapabilities.sonic_analysis`):** Returned in `GET /api/client/bootstrap` (`capabilities.sonic_analysis: true` on `:full` builds when the runtime probe succeeds, `false` on `:light` / `:medium`).
- **Live indexer status (`GET /api/system/sonic`):** Authenticated endpoint returning `SonicIndexStatus` (`available`, `state` in `unavailable` / `idle` / `indexing` / `yielding` / `paused`, `analyzed_tracks`, `total_tracks`, `pending_tracks`, `failed_tracks`, `workers`, `paused`, `yield_reason`, `model_name`, `last_error`).
- **Admin control (`POST /api/system/sonic/control`):** Admin-only endpoint accepting Dioxus 0.7's parameter-wrapped JSON body (the outer `"action"` key is the server function parameter name): `{"action": {"action": "pause"}}`, `{"action": {"action": "resume"}}`, `{"action": {"action": "rescan"}}`, or `{"action": {"action": "set_workers", "workers": 2}}` (`workers` from `1` to `4`).
- Listeners can monitor analysis progress in **Settings > Account**. Administrators can monitor, pause, resume, rescan or adjust the worker count in **Settings > System > Audio Analysis**. See [Endless](endless.md) for details.
