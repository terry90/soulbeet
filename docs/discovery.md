# Discovery & Listening Studio

This guide covers Soulbeet's Discovery & Listening Studio: **Play a Mood**, **Living Mixes**, **Daily Mixes**, **Weather-Reactive Moment Mixes**, **Track Sound Profile**, **Your Sound**, **Seasonal Packs**, rolling discovery profiles, fast **Triage Mode**, **Unified Start Radio**, and **Auto-delete**.

## Navidrome configuration

Your Soulbeet folder paths must point to the same physical directories that Navidrome's music library uses. The mount paths inside each container can differ (for example Soulbeet at `/music`, Navidrome at `/media/music`), as long as they map to the same files on the host. Soulbeet learns where each Navidrome library is from the files it imports; set `NAVIDROME_MUSIC_PATH` to where Soulbeet sees Navidrome's default library to give it that root from the start (see [configuration.md](configuration.md)).

## Soulbeet configuration

1. Go to **Settings > Discovery & Taste** in the Soulbeet web UI.
2. Optionally add your **ListenBrainz username**. Soulbeet then reads your ListenBrainz history too. The token is optional: with one, ListenBrainz allows more requests and ranks an artist's top tracks itself.
3. Optionally turn on **Also use Deezer for recommendations**. This sends the names of artists you play to Deezer, which has not approved this use, so it is off until you turn it on.
4. **Enable Discovery** for your library and pick your rolling profiles (`Conservative`, `Balanced`, `Adventurous`).
5. Optionally customize playlist names for each profile, set your cultural preferences (home country, preferred languages, and local/international ratio) for Seasonal Packs, and optionally set a city for weather-reactive Moment Mixes.
6. Hit **Generate** to run the first batch.

Discovery starts from the songs you played, starred, or rated 4 or 5 stars in Navidrome. Songs you rated 1 or 2 stars never count. With nothing played or starred yet, a run stops and the Discover page notes that no listening data is available yet. The page also lists the sources that fed the last run and any that failed.

## Discover Studio modes

Across Web, Desktop, and Android, Discover is organized into four modes: **For You**, **Play a Mood**, **Living Mixes**, and **Your Sound**.

Mixes, radio and Endless share a copy of each listener's Navidrome library for 45 seconds. The first request after expiry reads the library again. Concurrent requests share a successful read. If the song list and metadata are unchanged, existing mix plans can still be reused. Library and rating changes reported to Soulbeet clear the cache immediately.

When a linked library cannot be read, the server reports a failed refresh. Desktop and Android keep the previous mixes, pins and downloaded tracks until they receive a complete list.

### Play a Mood

**Play a Mood** lets you shape an instant listening session from your own library without waiting on a download or manually building a playlist:

- **1-tap Quick Moods:** Start immediately with built-in presets (`Late Night Calm`, `Upbeat & Sunny`, `Focus Instrumental`, `Deep Cuts`) without touching a slider.
- **Interactive mixer controls:** Dial in energy (`0` to `100`), pace in BPM (`30` to `260`), tactile feel chips (`Acoustic`, `Instrumental`, `Vocals`, `Chill`, `Warm`, `Upbeat`, `Danceable`, `Moody`, `Late Night`, `Intimate`, plus `Melancholic`, `Party`, and `High Energy`), styles/genres, release era/decades, and library rotation (`All Library`, `Favorites`, `Unheard`, `Rediscover`).
- **Live match count and preview:** Filters evaluate in memory via `POST /api/vibe/preview` (capabilities and facets via `GET /api/vibe/capabilities`), returning exact track counts and a playable preview immediately.
- **Save as a Living Mix:** Save any session directly into your personal Living Mixes via `POST /api/vibe/save-mix`.
- **Graceful 3-tier adaptation (`AudioAnalysisTier`):**
  - **`FullAudio`** (`:full` image with at least 40 analyzed library tracks): enables full sound character, style, mood, energy, and pace filtering.
  - **`BasicAudio`** (partial analysis or fewer than 40 full profiles): enables energy and pace controls where analyzed tracks exist alongside library metadata.
  - **`LibraryOnly`** (`:light` / `:medium` images, or before analysis runs): filters cleanly on Navidrome genres, moods, release eras, ID3 BPM tags, play history, and ratings.

### Living Mixes Studio

**Living Mixes** are dynamic contextual playlists stored in `contextual_mix_definitions` that update automatically as your library, listening history, schedule, or local weather changes:

- Save any **Play a Mood** session into `selection_rules.vibe`, or duplicate and customize built-in mixes.
- Attach optional time windows (`hour_window`), days of the week (`days_of_week`), weather conditions, and visibility rules (`always_surfaced`) so the right mix surfaces automatically at the right time.
- Edit, toggle, or remove personal Living Mixes at any time without ever deleting library files.

### Daily Mixes

**Daily Mixes** (`Daily Mix 1..N`) automatically group your library into distinct listening worlds so you can jump straight into one side of your taste without jarring genre switches:

- When audio analysis is available (`:full`), Soulbeet clusters your library into adaptive Taste Islands using local audio embeddings, style activations, and library tags, sequencing each mix smoothly.
- Specialty buckets (such as Musical/Soundtrack, Holiday, and Kids) are automatically separated into their own dedicated mixes when enough matching tracks exist so they never spill into everyday Daily Mixes.

### Weather-reactive Moment Mixes

Built-in **Moment Mixes** (such as Drive, Morning, Focus, Late Night, and weather-triggered mixes) materialize on demand as a hybrid blend of owned Navidrome tracks and fresh staged discovery tracks, with optional static playlist sync to Navidrome. Launch them from Discover, the Command Palette, Desktop, or Android Auto.

To match current conditions without blocking Discover, local weather resolution uses a strict 2.5-second timeout, rounds coordinates to `0.1` degrees for privacy and cache sharing, caches forecasts for 30 minutes, and resolves location in this priority order:

1. **Opt-in live coarse client coordinates** (when enabled on Android or Web), following a moving listener without using IP geolocation.
2. **Saved city coordinates** set in your Taste profile (`Settings > Discovery & Taste`, geocoded via Open-Meteo), skipping IP geolocation entirely.
3. **IP geolocation fallback** via GeoJS (`https://get.geojs.io`), using the client's public IP from reverse-proxy headers (or server egress IP on a private LAN), paired with live weather from **Open-Meteo** (`https://api.open-meteo.com`).

### Track Sound Profile (`Sounds Like This` & `Drift From Here`)

Open **Sound Profile & Similar** from any track menu or the Now Playing sheet (`GET /api/vibe/track-profile/{song_id}`) to view warm, human-readable sound traits (energy meter, pace, moods, and styles) alongside:

- **Sounds Like This:** Immediately playable library tracks that share a similar feel, with one-tap Play and Play Next.
- **Drift From Here:** Starts a continuous listening flow seeded from that track.
- **Offline fallback:** On Desktop and Android, Track Sound Profile continues working offline using `client-core`'s synced local neighbor graph and SQLite library metadata.

### Your Sound

**Your Sound** (`GET /api/vibe/your-sound`) presents a cached, library-first portrait of your music collection and listening character: your signature styles and feels, energy and pace profile, and clickable favorite eras that jump straight into **Play a Mood** pre-filtered to that era.

## Staged discovery & curation

### Rolling profiles (Conservative, Balanced, Adventurous)

- Discovery creates a `Discovery/` directory inside your personal library folder, with subdirectories per profile (for example `Discovery/Balanced/`, `Discovery/Adventurous/`).
- Tracks are downloaded, imported via beets into the profile subdirectory, and tagged.
- Each run starts from your top artists and favourites, plus a few artists you play a little less. Which of those it picks changes every ISO week, so the starting points rotate, while the runs and previews of one week start from the same artists and reuse their cached lookups.
- A smart playlist is created in Navidrome (via the native API) for each profile. It holds the songs of your own `Discovery/<profile>/` folder only, by its path in Navidrome's library, so users who share one library each get their own tracks. To know that path Soulbeet needs the library's root: it learns it from an import, from one of your discovery tracks once Navidrome lists it, or from `NAVIDROME_MUSIC_PATH`. Until then no playlist is made. The playlist auto-updates as Navidrome scans new files. Later runs update that same playlist in place so players keep its ID; a new one is made only when Navidrome no longer has it.

### Seasonal Packs

Seasonal Packs are calendar-windowed contextual collections (such as `winter_holiday` and `new_years_eve`, plus custom admin or user mixes) reconciled as Navidrome smart playlists under `Discovery/Seasonal/<slug>/`, with automatic post-expiry cleanup once a seasonal window ends.

- **Cultural Taste DNA and steering:** Each user has a `UserCultureProfile` (`home_country`, `preferred_languages`, `local_culture_ratio`, plus inferred regional weights and tags from listening history). You can steer any active Seasonal Pack between more local, balanced, or more international mixes.
- **Core taste isolation (`exclude_from_core_taste`):** Tracks staged for Seasonal Packs are marked `exclude_from_core_taste = 1`, keeping holiday or seasonal listening out of your core rolling profiles so December plays do not skew your January recommendations.

### Triage Mode (Keep / Drop with 5-second undo)

Pending discovery tracks can be triaged directly inside the Web Studio Player, Desktop app, and Android app without switching to Navidrome:

- **Keep (Promote):** Moves the staged track out of `Discovery/` into your permanent library folder via beets.
- **Drop:** Hides the track from your triage list immediately and opens a 5-second Undo bar. If you do not click Undo before the timer expires (or once another drop displaces it), Soulbeet commits the removal and records the track in `discovery_rejections` so it is not recommended again.
- **Repeated drops** count distinct songs by the same artist across your rolling profiles over the past 180 days. One drop affects only that song. Two halve the artist’s score for new suggestions, three reduce it to a quarter, and four or more stop new suggestions from that artist. Seasonal Pack drops do not count. An artist with a song you kept is exempt.

These preferences also apply when Soulbeet reuses earlier suggestions to refill a playlist. They can change the order of tracks waiting for review. Music already downloaded for review stays available until you act on it or it expires.

### On-Keep archival FLAC upgrade

Tracks acquired via a fast lossy path are recorded in `fast_acquisitions` without scheduling any automatic replacement. Only when you explicitly **Keep**, **Star**, or **Promote** a track does Soulbeet enqueue a low-priority background archival upgrade job (polled every 120 seconds, up to 3 attempts) to search for a lossless FLAC copy on an archival backend (Soulseek by default) and import it with guarded replacement, preserving Navidrome song identity, ratings, and playlist memberships.

### Unified Start Radio & Endless Integration

Start an on-demand radio queue from any track or artist across Web (track menus, album/artist views, shortcut `R`, Command Palette), Desktop, Android, and Android Auto. `POST /api/radio/start` runs on the unified audio-and-graph engine shared with [Endless playback](endless.md):

- On `:full` servers, Start Radio blends local audio analysis (style, mood, tempo, Camelot key, and energy), ListenBrainz Labs similar recordings and similar artists, optional Deezer related artists, and Navidrome metadata.
- On `:light` and `:medium` servers, it uses the same music graph and library metadata scoring without local audio analysis.
- **Opt-in staged Discovery in Endless:** By default, Endless only queues permanent library tracks (`endless_include_discovery = false`) so unreviewed staged Discovery files do not interrupt regular listening. Enable **Include staged Discovery tracks** in **Settings > General & Playback > Endless Playback** (or **Settings** on Android) to let Endless weave pending Discovery tracks into your continuous playback sessions.

## How background runs and reconciliation work

- The Soulseek server silently drops searches that contain a phrase on its exclusion list, often a well-known artist name or title. A search no peer answers is sent again with wildcards in place of some words ([mcp.md, Known limits](mcp.md#known-limits) explains how). A track whose search found nothing in 3 runs in a row is not searched again.
- After a run imports tracks, Soulbeet starts a Navidrome scan and waits up to two minutes for it. Navidrome lets only admins start one, so for a user whose Navidrome account is not an admin, Soulbeet starts it with your configured Navidrome Admin Service Account (or another linked admin account). When no linked account may scan, the tracks appear at Navidrome's next own scan (file watcher or scan schedule). [mcp.md, "Navidrome scans"](mcp.md#navidrome-scans) says more.
- **`song_id` reconciliation:** If a newly imported pending discovery track is not yet linked to its Navidrome `song_id` (for example while Navidrome finishes scanning), Soulbeet reconciles pending tracks against Navidrome's index right after generation scans and lazily whenever triage queues, discovery tracks, or contextual mixes are loaded.
- Every 6 hours, an automation task syncs ratings, creates playlists if missing, cleans up expired seasonal packs, and regenerates expired discovery batches. A pending track expires only when that cycle's rating sync read it and found it below your promote threshold: when the sync fails, or the promote of a track you rated fails, the track stays until a later cycle. Recommendations for the profiles you selected are refreshed on their own 6-hour cycle, only for users with discovery enabled and a personal library folder configured. The cycle starts at a random point in the first 6 hours after Soulbeet starts.

## Auto-delete

When enabled (**Settings > Library & Quality > Auto-delete**), 1-star tracks are deleted from disk during rating sync. Soulbeet finds each track's file from Navidrome's library path, so it needs the library root (learned from imports, or `NAVIDROME_MUSIC_PATH`). A track another listener rated above 1 star, starred, or keeps in a playlist is kept, and so is any track Soulbeet cannot check; **Settings > Library & Quality > Deletion Checks** lists what was kept and why. [mcp.md, "What every deletion checks"](mcp.md#what-every-deletion-checks) lists every check.
