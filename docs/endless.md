# Endless Playback & Local Audio Analysis

Endless keeps music playing seamlessly after your queued tracks finish by picking matching songs from your own Navidrome library. It is **ON by default** across Web, Desktop, Android, and Android Auto, and works on every Soulbeet image tier.

- On `:light` (`:latest`) and `:medium` (`:latest-medium`), Endless blends music knowledge graphs (ListenBrainz Labs similar recordings and similar artists, plus optional Deezer related artists) with Navidrome metadata (genres, moods, languages, groupings, BPM, musical key, ReplayGain loudness, release era, play history, ratings, and favorites).
- On `:full` (`:latest-full`), Soulbeet adds a **100% local audio analysis engine** (`/opt/sonic`) that extracts audio embeddings, Discogs-400 style activations, 11 Essentia semantic and mood/theme heads, BPM, Camelot key, and energy directly on your server so Endless transitions, Daily Mixes, Play a Mood, Living Mixes, Track Sound Profiles, and Your Sound reflect how tracks actually sound, even for obscure releases with sparse tags.

## How capabilities scale across tiers

| Capability | `:light` / `:medium` | `:full` |
| --- | --- | --- |
| Endless continuation (`POST /api/endless/next`) | Included (Graph + Metadata) | Included (Audio Analysis + Graph + Metadata) |
| Unified Start Radio (`POST /api/radio/start`) | Included (Graph + Metadata) | Included (Audio Analysis + Graph + Metadata) |
| Play a Mood & Living Mixes (`POST /api/vibe/preview`) | `LibraryOnly` tier (genres, moods, eras, ID3 BPM, ratings) | `FullAudio` tier (full energy, pace, feel chips, analyzed styles, eras, rotation) |
| Daily Mixes (Taste Islands) | Tag & library-based grouping | Audio-embedding + style-guided Taste Islands + specialty separation |
| Track Sound Profile & Your Sound | Metadata traits + library similarity | Full human-translated sound traits, `Sounds Like This`, `Drift From Here`, and audio portrait |
| Local ONNX audio models (`/opt/sonic`) | Not bundled (`SONIC=false`) | Bundled in `/opt/sonic` (`SONIC=true`) |
| Extracted BPM, Camelot key, and energy | Uses existing Navidrome tags when present | Computed locally from audio and cached in SQLite |
| Offline Endless & Track Sound fallback on Desktop / Android / Android Auto | Local SQLite metadata, artist, genre, and rating scoring | Delta-synced top-15 neighbor graph (`track_sonic_neighbors`), falling back to local metadata |

When `:full` is running and tracks are still being indexed in the background, Endless uses audio similarity for every analyzed track and blends seamlessly with graph and metadata signals for tracks that have not been analyzed yet. Play a Mood automatically adapts through three tiers (`LibraryOnly` -> `BasicAudio` -> `FullAudio` once 40+ tracks have full profiles).

## The queue

The web player, the desktop app and the Android queue sheet show the queue in the same order: the song that plays, **Up next**, **Endless** and **Earlier**.

- **Up next** holds the songs you queued from an album, playlist, search result or song menu (`QueueItemOrigin::Manual`). Endless never overwrites or reorders them.
- **Endless** holds the songs Soulbeet adds behind them (`QueueItemOrigin::Endless`). Each one says briefly why it was picked, such as `Similar vibe`, `Related artist`, `Same mood`, `Harmonic flow`, `Smooth tempo flow`, `Forgotten gem` or `From your favorites`.
- **Earlier** holds what already played.

The switch in the Endless row turns it on or off. Turning it off takes the Endless songs that have not played yet out of the queue and leaves the current song and **Up next** alone. Open the row for the rest:

- **Music variety** is also available in **Settings > General**.
  - **Familiar** stays close to the sound and mood of the current song.
  - **Balanced** (default) blends audio similarity, related artists, mood, harmonic and tempo flow, and favorites or forgotten gems.
  - **Adventurous** reaches further across related genres, deeper library cuts and broader musical neighbors.
- **Refresh songs** replaces the Endless songs with a new batch.

### Edit the queue

Choose **Edit** to move or remove songs. With a mouse, the same tools appear when you point at a song, so you can skip **Edit**.

- **Move:** Drag a song by its handle. To move it without dragging, choose the handle and then **Move up** or **Move down**. An Endless song that you move up among your own becomes one of them, so it stays when you refresh Endless or turn it off. **Add to up next** in the same dialog does that directly.
- **Remove:** Choose the minus. **Undo** puts the song back between the songs it stood between, also in a shuffled queue.
- **Clear up next** removes everything that follows. The current song plays on and **Earlier** stays. **Undo** brings the songs back. Endless waits during those five seconds and then finds new songs if it is on.

**Save playlist** saves the whole queue in the order it plays. While you control another device, you can remove songs from its queue and switch Endless. Moving, clearing and saving stay on the device that plays.

### Repeat behavior

Edit the number of songs to add and when to add them under **Settings > Advanced > Queue and radio**. Your repeat mode determines whether the queue refills.

- **Repeat Off:** When remaining unplayed tracks drop to your refill threshold (`endless_trigger_remaining`, default `2`), Soulbeet fetches the next batch (`endless_batch_size`, default `5`) in the background so playback never stalls at the end of a track.
- **Repeat One:** Repeats the current track without triggering Endless refills.
- **Repeat All:** Loops your existing queue without appending Endless tracks.

### Connect 2.0 sync (`SetEndless`)

Endless state travels with Soulbeet Connect sessions. Remote controllers can toggle Endless on a target player via `ConnectCommand::SetEndless { enabled }`, and playback handoffs preserve both `Up Next` and `Endless` provenance along with the active Endless state.

## Live skip steering and hard guardrails

Endless adapts in real time to what you listen through and what you skip:

- **Session recency profile:** The most recently played tracks (up to 5 seeds, exponentially weighted toward the latest track) define your active session profile alongside seed artists, genres, moods, BPM, and key.
- **Early-skip steering:** Skipping a track early (before `min(30s, 30% of track duration)`) records it in `recent_skipped_ids` instead of `recent_played_ids`. The engine immediately excludes skipped tracks, steers the session away from skipped tracks, and strongly penalizes the skipped artist for upcoming picks.
- **Hard guardrails (never relaxed):**
  - **1-star tracks are never played:** Any track with `rating == 1` is unconditionally excluded.
  - **Discovery previews** are excluded by default. Allow them in **Settings > Advanced > Queue and radio**. This changes automatic suggestions for Endless and radio. [Listening history](clients.md#discovery-previews-in-listening-history) stays independent.
  - **Cooldowns:** Endless enforces artist cooldowns (4-track window) and album cooldowns (6-track window) so consecutive picks stay varied.

## Technical architecture: local Sonic engine (`:full` image)

This section documents internal container and model details for operators running `:latest-full`. On `:full` builds (`SONIC=true` in `build/tiers/full.env`), Soulbeet ships a self-contained runtime in `/opt/sonic`, completely isolated from beets (`/opt/venv`) and yt-dlp (`/opt/ytdlp`) so Python wheel pins never collide.

### Feature extraction pipeline

- **Base extractor:** MTG-UPF Essentia `discogs-effnet-bsdynamic-1.onnx` (verified by SHA-256 at build time in `build/sonic/model.sha256`), running CPU-only via `onnxruntime` and `numpy`. Produces:
  - 1280-dimensional L2-normalized audio embeddings (stored compactly as IEEE 754 `float16` little-endian, `2,560` bytes per track) plus pre-normalization norm.
  - Discogs-400 style activations (`[400]` class probabilities) used for Taste Islands (Daily Mixes), Play a Mood style matching, and Your Sound.
- **11 semantic and mood/theme heads** (all verified by SHA-256 in `build/sonic/model.sha256` and evaluated on the raw 1280-dim embeddings):
  - 10 scalar classification/regression heads: `voice_instrumental`, `danceability`, `mood_acoustic`, `mood_aggressive`, `mood_relaxed`, `mood_happy`, `mood_sad`, `mood_party`, `engagement_regression`, and `approachability_regression`.
  - `mtg_jamendo_moodtheme-discogs-effnet-1.onnx` (multi-label mood and theme activations powering feel chips and Track Sound Profiles).
- **Audio decode:** Static `ffmpeg` / `ffprobe` decodes a **60-second middle crop** at 16 kHz mono so long mixes and live sets analyze in seconds while capturing the core of each track.
- **Pure-NumPy musical features:** BPM estimate (onset flux + harmonic autocorrelation), Camelot key (chromagram + Krumhansl-Schmuckler tonal profiles), and normalized RMS energy (`0.0` to `1.0`).
- **Persistence:** Cached in `track_audio_features` alongside `file_size`, `file_mtime`, and `analyzer_version` so upgraded analyzer versions backfill cleanly while unchanged tracks are skipped.
- **Stream fallback:** The indexer reads local audio files directly whenever Navidrome's path maps to a mounted disk path inside Soulbeet. If a file is not locally accessible on disk, the worker automatically falls back to Navidrome's authenticated `/rest/stream` endpoint.

### NAS-friendly background indexing

Audio analysis is designed to stay invisible on modest home servers and NAS boxes:

- **Low CPU priority:** Each worker runs as `python3 -I /opt/sonic/worker.py` (wrapped with `nice -n 15` when available on `PATH`, and calling `os.nice(15)` in-process inside `worker.py` so low-priority execution works inside the distroless `:full` container too) with `OMP_NUM_THREADS=1` and ONNX Runtime `intra_op_num_threads = 1`.
- **One worker** runs by default. Choose between one and four in **Settings > System > Audio Analysis** or set `SOULBEET_SONIC_WORKERS`.
- **Automatic yielding:** The indexer continuously monitors Soulbeet activity and pauses itself (`Yielding`) whenever active downloads, beets imports, or library import batches are running. After a short grace period (`15s`), yielding workers shut down cleanly to free RAM.
- **Zero idle RAM:** Once pending tracks finish, all Python/ONNX worker processes exit completely (0 MB idle worker RAM). A lightweight periodic sweep checks every 10 minutes for newly added library tracks.
- **Immediate post-import priority:** Newly imported tracks from downloads or library imports are pushed to the front of the priority queue and analyzed right away once the import finishes.
- **Resumable and deduplicated:** Rows in `track_audio_features` are keyed by `(library_id, path)` plus `file_size`, `file_mtime`, and `analyzer_version`. Restarts never re-analyze unchanged files, and unreadable files are recorded with their error so the indexer moves on cleanly.

### Admin controls and API endpoints

Listeners can check progress in **Settings > Account**. Administrators can pause, resume, rescan or change the worker count under **Settings > System** or through the API.

- `GET /api/system/sonic` (authenticated): returns `SonicIndexStatus` (`available`, `state`, `analyzed_tracks`, `total_tracks`, `pending_tracks`, `failed_tracks`, `workers`, `paused`, `yield_reason`, `model_name`, `last_error`).
- `POST /api/system/sonic/control` (admin only): accepts Dioxus 0.7's parameter-wrapped JSON body (the outer `"action"` key is the server function parameter name): `{"action": {"action": "pause"}}`, `{"action": {"action": "resume"}}`, `{"action": {"action": "rescan"}}`, or `{"action": {"action": "set_workers", "workers": 2}}` (with `workers` from `1` to `4`).
- `GET /api/client/bootstrap` advertises `capabilities.sonic_analysis` so clients know whether the connected server has local audio analysis enabled.

## Offline Endless & similarity (`client-core`, Desktop, Android, Android Auto)

Native clients built on `lib/client-core` provide seamless Endless playback and Track Sound Profile similarity even without a network connection:

1. **Delta neighbor graph sync:** During sync, `client-core` calls `GET /api/client/sonic-neighbors?since_version=<rev>`. The server exports the top-15 nearest neighbors per track plus BPM, Camelot key, and energy, skipping the payload whenever the revision has not changed. Edges are persisted locally in the client's `track_sonic_neighbors` SQLite table.
2. **Online-first with 1.5s fallback:** When online, `client-core` calls `POST /api/endless/next` with a **1.5-second timeout** so you get the full server-side ranking. If the server is unreachable, offline, or slower than 1.5 seconds, `client-core` seamlessly computes the next Endless batch locally from `track_sonic_neighbors` (walking neighbor edges from recent seeds with early-skip repulsion, feel calibration, and artist/album cooldowns).
3. **Offline Track Sound Profile fallback:** Desktop and Android use the same synced `track_sonic_neighbors` and local SQLite metadata to power `Sounds Like This` and `Drift From Here` while offline.
4. **Non-sonic tier fallback:** When connected to a `:light` or `:medium` server (no neighbor graph), offline Endless falls back to local SQLite artist, genre, mood, rating, and favorite similarity.
5. **Headless Android Auto:** `SoulbeetMediaLibraryService` triggers Endless refills directly inside the media service (without needing the phone UI open) so car playback continues smoothly through dead zones and underground garages, and exposes Endless state in Android Auto.

## Unified Start Radio

All **Start Radio** actions across Web (track menus, album/artist views, shortcut `R`, Command Palette), Desktop, Android, and Android Auto call the unified `POST /api/radio/start` endpoint backed by the same engine as Endless. Starting radio seeds a tailored station from your chosen track or artist and pairs naturally with Endless continuation once the station plays through.

## Privacy & Third-Party Licensing

- **100% local audio processing:** Audio files and extracted audio features never leave your server. See [PRIVACY.md](../PRIVACY.md) for full details on local audio analysis, ListenBrainz Labs `similar-recordings` (keyless, cached 30 days), optional Open-Meteo/GeoJS weather lookups, and optional opt-in Deezer related artists (cached 30 days).
- **Third-party model notice:** The MTG-UPF Essentia ONNX model weights bundled in `:full` (`discogs-effnet-bsdynamic-1.onnx` and its 11 classification/regression heads) are licensed under **CC-BY-NC-SA 4.0** by MTG-UPF. Soulbeet's source code remains MIT-licensed, and `:light` / `:medium` images do not include these weights. See [NOTICE](../NOTICE).
