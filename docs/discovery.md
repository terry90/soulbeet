# Discovery & Listening Studio

This guide covers Soulbeet's Discovery & Listening Studio: **Play a Mood**, **Living Mixes**, **Daily Mixes**, **Weather-Reactive Moment Mixes**, **Track Sound Profile**, **Your Sound**, **Seasonal Packs**, rolling discovery profiles, fast **Triage Mode**, **Unified Start Radio**, and **one-star deletion**.

## Navidrome configuration

Your Soulbeet folder paths must point to the same physical directories that Navidrome's music library uses. The mount paths inside each container can differ (for example Soulbeet at `/music`, Navidrome at `/media/music`), as long as they map to the same files on the host. Soulbeet learns where each Navidrome library is from the files it imports; set `NAVIDROME_MUSIC_PATH` to where Soulbeet sees Navidrome's default library to give it that root from the start (see [configuration.md](configuration.md)).

## Soulbeet configuration

Open **Settings > Discovery** on web, desktop, Android or iPhone while connected to a compatible Soulbeet server. Discovery downloads songs for you to try in your personal music folder. New accounts start with **Comfort Zone**, **Fresh Picks** and **Deep Cuts** on. Each mix aims for ten songs with seven days to review each pick. **Skip live recordings** starts on for new searches and picks. [Seasonal mixes](#seasonal-packs) start on too. They have their own calendar, and nobody asks you to keep or drop their songs. New seasonal downloads also require Discovery mixes to be on.

Discovery stays pending until there is enough listening data. On the web, check your music folder in **My Library** and link Navidrome in **Account**. Then play, favorite or rate some songs. Discovery uses plays, favorites and ratings of four or five stars. One- and two-star songs are excluded. Discover shows which sources contributed or failed.

In **Discovery**, select a mix to change its name, number of songs (1 to 50) or days to review (1 to 90). For example, you can give yourself 14 days to try **Fresh Picks** without changing the other mixes. Saved changes follow your account.

Reducing the number of songs limits future refills. Shortening the review period can delete existing unkept picks on the next check. Turning off one mix removes its playlist from Navidrome. Its songs stay for now and can still expire while Discovery runs. To stop all mixes, turn off **Discovery mixes**.

On the web, go to **Discovery > Connected services** to add a ListenBrainz username and use its history. Publishing feedback is a separate, optional choice that requires a token. Favorites and ratings of four or five stars can become public likes. Drops and ratings of one or two stars can become public dislikes. **Recommendations from Deezer** sends artist names to Deezer only when enabled. Neither setting controls [preview listening history](clients.md#discovery-previews-in-listening-history).

## Discover Studio modes

Across Web, Desktop, and Android, Discover is organized into four modes: **For You**, **Play a Mood**, **Living Mixes**, and **Your Sound**.

Mixes, radio and Endless share a copy of each listener's Navidrome library for 45 seconds. The first request after expiry reads the library again. Concurrent requests share a successful read. If the song list and metadata are unchanged, existing mix plans can still be reused. Library and rating changes reported to Soulbeet clear the cache immediately.

When a linked library cannot be read, the server reports a failed refresh. Desktop and Android keep the previous mixes, pins and downloaded tracks until they receive a complete list.

### Illustrated covers

Quick moods, Drive, Rainy Day and the first six Daily Mixes keep the same illustration wherever you find them, including in your library. Android Auto shows a still image.

On web and desktop, hover over a card or reach it with the keyboard to preview the motion. The playing card keeps moving after you leave it. On Android TV, the playing mix moves. On iPhone, the selected mood moves while you adjust your mix. Turn on reduced motion in your device settings to keep the artwork still.

### Play a Mood

**Play a Mood** lets you shape an instant listening session from your own library without waiting on a download or manually building a playlist:

- **Quick moods:** Four built-in presets (`Late Night Calm`, `Upbeat & Sunny`, `Focus Instrumental`, `Deep Cuts`). Select a card to fill in its filters. On web, desktop and Android, the pink border marks your choice and the round button starts or pauses that mood. On iPhone, use **Play mix** below the filters. Android Auto offers the same four under **Radio**.
- **Interactive mixer controls:** Dial in energy (`0` to `100`), pace in BPM (`30` to `260`), tactile feel chips (`Acoustic`, `Instrumental`, `Vocals`, `Chill`, `Warm`, `Upbeat`, `Danceable`, `Moody`, `Late Night`, `Intimate`, plus `Melancholic`, `Party`, and `High Energy`), styles/genres, release era/decades, and library rotation (`All Library`, `Favorites`, `Unheard`, `Rediscover`).
- **Match count and preview:** Filters evaluate in memory via `POST /api/vibe/preview` (capabilities and facets via `GET /api/vibe/capabilities`), returning exact track counts and a playable preview. The count always belongs to the filters on screen: while a new one is on its way, or when it could not load, **Play mix** waits and the last count is named as such. **Play mix** starts up to 50 songs.
- **Save as a Living Mix:** Save any session directly into your personal Living Mixes via `POST /api/vibe/save-mix`.
- **Graceful 3-tier adaptation (`AudioAnalysisTier`):**
  - **`FullAudio`** (`:full` image with at least 40 analyzed library tracks): enables full sound character, style, mood, energy, and pace filtering.
  - **`BasicAudio`** (partial analysis or fewer than 40 full profiles): enables energy and pace controls where analyzed tracks exist alongside library metadata.
  - **`LibraryOnly`** (`:light` / `:medium` images, or before analysis runs): filters cleanly on Navidrome genres, moods, release eras, ID3 BPM tags, play history, and ratings.

### Living Mixes Studio

**Living Mixes** are dynamic contextual playlists stored in `contextual_mix_definitions` that update automatically as your library, listening history, schedule, or local weather changes:

- Save any **Play a Mood** session into `selection_rules.vibe`, or duplicate and customize built-in mixes. To choose a different cover color, make a personal copy. The original keeps its artwork.
- Attach optional time windows (`hour_window`), days of the week (`days_of_week`), weather conditions, and visibility rules (`always_surfaced`) so the right mix surfaces automatically at the right time.
- Edit, toggle, or remove personal Living Mixes at any time without ever deleting library files.

### Daily Mixes

**Daily Mixes** (`Daily Mix 1..N`) automatically group your library into distinct listening worlds so you can jump straight into one side of your taste without jarring genre switches:

- When audio analysis is available (`:full`), Soulbeet clusters your library into adaptive Taste Islands using local audio embeddings, style activations, and library tags, sequencing each mix smoothly.
- Specialty buckets (such as Musical/Soundtrack, Holiday, and Kids) are automatically separated into their own dedicated mixes when enough matching tracks exist so they never spill into everyday Daily Mixes.

### Weather-reactive Moment Mixes

Built-in **Moment Mixes** (such as Drive, Morning, Focus, Late Night, and weather-triggered mixes) materialize on demand as a hybrid blend of owned Navidrome tracks and fresh staged discovery tracks, with optional static playlist sync to Navidrome. Launch them from Discover, the Command Palette, Desktop, or Android Auto.

To match current conditions without blocking Discover, local weather resolution uses a strict 2.5-second timeout, rounds coordinates to `0.1` degrees for privacy and cache sharing, caches forecasts for 30 minutes, and resolves location in this priority order:

1. **Opt-in live coarse client coordinates** (when enabled on Android, iPhone or Web), following a moving listener without using IP geolocation.
2. **Saved city** under **Settings > Discovery > Region, languages and weather**. Open-Meteo looks up the coordinates, so the server can skip IP geolocation.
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
- Each run starts from your top artists and favorites, plus a few artists you play a little less. Which of those it picks changes every ISO week, so the starting points rotate, while the runs and previews of one week start from the same artists and reuse their cached lookups.
- A smart playlist is created in Navidrome (via the native API) for each profile. It holds the songs of your own `Discovery/<profile>/` folder only, by its path in Navidrome's library, so users who share one library each get their own tracks. To know that path Soulbeet needs the library's root: it learns it from an import, from one of your discovery tracks once Navidrome lists it, or from `NAVIDROME_MUSIC_PATH`. Until then no playlist is made. The playlist auto-updates as Navidrome scans new files. Later runs update that same playlist in place so players keep its ID; a new one is made only when Navidrome no longer has it.

### Seasonal Packs

A Seasonal Pack is a mix for a time of the year, such as Christmas or New Year's Eve, or one that you or an admin made. Soulbeet fills it with downloaded songs and with songs of your library that fit. The downloaded ones are not Discovery songs: they do not wait for Keep or Drop, and they are not in the triage list.

- **They stay until the season is over.** The built-in mixes add four to nine grace days. After that Soulbeet deletes the songs you did not add to your library. A mix without dates has no end, so its songs stay for as long as it is on. If you turn that mix or **Seasonal mixes** off, or delete the mix, its songs expire 30 days after download. The next cleanup can remove songs already that old. If you delete a mix with dates, its songs keep their last deadline, even if you create another mix with the same name.
- **Add to library** moves the song into your library. It stays in the mix until the season ends, and no other song is downloaded in its place. From then on it is a song of your library like any other. Next year's mix does not include it only because of this.
- **Remove from mix** deletes the downloaded song and does not suggest it again. Soulbeet looks for another song to take its place. Your library does not change.
- **The heart** adds the song to your favorites and to your library. It stays in the mix too.
- **Ratings from other apps** add the song to your library or take it out of the mix, by the [same rule](#ratings-from-other-apps) as for a Discovery pick.
- **In Navidrome** each built-in pack is a smart playlist of the songs in `Discovery/Seasonal/<slug>/` and the ones you added to your library from there. It is removed when the season is over or no such song is left. A pack that you make or copy in the apps has no Navidrome playlist.
- **Cultural Taste DNA and steering:** Each user has a `UserCultureProfile` (`home_country`, `preferred_languages`, `local_culture_ratio`, plus inferred regional weights and tags from listening history). You can steer any active Seasonal Pack between more local, balanced, or more international mixes.
- **Seasonal listening** is excluded from the tracks used to build your regular Discovery mixes. Reported plays can still affect listening statistics and suggestions based on artists.

### Triage Mode (Keep / Drop with 5-second undo)

Pending discovery tracks can be triaged directly inside the Web Studio Player, Desktop app, and Android app without switching to Navidrome:

- **Keep (Promote):** Moves the staged track out of `Discovery/` into your permanent library folder via beets.
- **Drop:** Hides the track from your triage list immediately and opens a 5-second Undo bar. If you do not click Undo before the timer expires (or once another drop displaces it), Soulbeet commits the removal and records the track in `discovery_rejections` so it is not recommended again. Undo puts the song back at its place in the queue without touching what plays. If another queue took over meanwhile, the song is back in Discover only, and the message says so. That is also the case after the last New pick, because the queue from before comes back at once.
- **Favorite & keep** promotes the track and marks it as a favorite.
- **Listening to New picks** puts your queue aside until you are done with them. [The queue that waits behind New picks](#the-queue-that-waits-behind-new-picks) says when it comes back.
- **Repeated drops** count distinct songs by the same artist across your rolling profiles over the past 180 days. One drop affects only that song. Two halve the artist’s score for new suggestions, three reduce it to a quarter, and four or more stop new suggestions from that artist. Seasonal Pack drops do not count. An artist with a song you kept is exempt.

The buttons always stand in this order: **Drop**, **Favorite & keep**, **Keep**. After a decision, **Remove**, **Favorite** and **Radio** take the same three places. Where there is little room, the player bar and track rows show only Drop and Keep. A new track that slides under your finger after a decision takes no press for 0.6 seconds. In the player bar of a phone **Drop** stands where other songs have **Next**, so there it takes no press for 1.5 seconds after such a song. If the server refuses a decision, the three choices come back with the days left and one message. In the desktop app and on Android that also happens for a decision made offline or before the app was restarted. A server that cannot be reached refuses nothing, and neither does one whose Navidrome account has to be linked again: the track keeps your decision, which waits among the failed changes until you send it again: **Try again** in Activity of the desktop app, **Retry Failed** in the settings on Android.

These preferences also apply when Soulbeet reuses earlier suggestions to refill a playlist. They can change the order of tracks waiting for review. Music already downloaded for review stays available until you act on it or it expires.

### The queue that waits behind New picks

The same on the website, in the desktop app, on an Android phone and in the car:

- **It waits whole.** Nothing is taken out of it while it waits. When it comes back, the songs that are gone by then are left out: dropped with the time for Undo over, removed, or deleted, also with their album. A song you only hid stays. If the song it stood on is gone, it starts at the next one.
- **It comes back paused, at its song and position, when no pick is left to play:** the last one ends, you press Next on the last one, from any place, or you drop the last one in the order of play, with shuffle too. A press on the pick that plays, **Stop preview**, brings it back as well. Songs you added to the picks play first, so with them the button says Pause and only pauses. With repeat all the picks start again.
- **Anything newer wins,** and [Endless](endless.md) then goes on as usual: something else you play, Clear, after which nothing waits behind the next picks either, Track Radio or anything else that replaces what comes next, a queue sent from another device, also while its songs are still being looked up, and signing out. Undo of a Clear brings the wait back too.
- **It belongs to the device it was put aside on.** While you control another device it is not sent there and does not come back here. It waits until you stop controlling.
- **Turning off or refreshing Endless** also clears its upcoming suggestions from the waiting queue. Your current song, listening position and songs you added stay in place.
- **A second pick has the same queue behind it.** Starting New picks again, on the phone or in the car, never throws away a queue that already waits. Songs you added to the first picks join its end. If nothing was there before them, those songs wait with the picks they were added to.

A reload or restart forgets the queue that waits. So does swiping the Android app away.

### Automatic quality upgrades

In **Settings > My Library > Download quality**, choose which downloads Soulbeet may replace with lossless FLAC in the background. **All eligible songs** is the default for new accounts. **Favorites and kept songs** waits until you favorite or keep a song. **Off** stops new automatic upgrades. Work already in progress may finish. Manual upgrades remain available. Better copies can take more space. Automatic upgrades skip music imported with **Leave files untouched**.

### Unified Start Radio & Endless Integration

Start an on-demand radio queue from any track or artist across Web (track menus, album/artist views, shortcut `R`, Command Palette), Desktop, Android, and Android Auto. `POST /api/radio/start` runs on the unified audio-and-graph engine shared with [Endless playback](endless.md):

- On `:full` servers, Start Radio blends local audio analysis (style, mood, tempo, Camelot key, and energy), ListenBrainz Labs similar recordings and similar artists, optional Deezer related artists, and Navidrome metadata.
- On `:light` and `:medium` servers, it uses the same music graph and library metadata scoring without local audio analysis.
- Endless and radio skip previews by default. To include them, open **Settings > Advanced > Queue and radio**. This leaves [listening history](clients.md#discovery-previews-in-listening-history) unchanged.

## How background runs and reconciliation work

- The Soulseek server silently drops searches that contain a phrase on its exclusion list, often a well-known artist name or title. A search no peer answers is sent again with wildcards in place of some words ([mcp.md, Known limits](mcp.md#known-limits) explains how). A track whose search found nothing in 3 runs in a row is not searched again.
- After a run imports tracks, Soulbeet starts a Navidrome scan and waits up to two minutes for it. Navidrome lets only admins start one, so for a user whose Navidrome account is not an admin, Soulbeet starts it with your configured Navidrome Admin Service Account (or another linked admin account). When no linked account may scan, the tracks appear at Navidrome's next own scan (file watcher or scan schedule). [mcp.md, "Navidrome scans"](mcp.md#navidrome-scans) says more.
- **`song_id` reconciliation:** If a newly imported pending discovery track is not yet linked to its Navidrome `song_id` (for example while Navidrome finishes scanning), Soulbeet reconciles pending tracks against Navidrome's index right after generation scans and lazily whenever triage queues, discovery tracks, or contextual mixes are loaded.
- The server checks for gaps, expired picks and rating changes about every six hours. Each song has its own review period. A failed rating check can delay expiry. Songs of a [Seasonal Pack](#seasonal-packs) stay until their season is over.

## Ratings from other apps

**Settings > My Library > Use ratings from other apps** starts off for new accounts. When enabled, the default rule keeps a Discovery pick rated three stars or higher in another app, leaves two stars pending and removes a one-star pick. Keeping a pick can replace an earlier copy. A matching rating made in Soulbeet alone does not trigger this rule.

On the web, change the minimum under **Advanced > Ratings from other apps**. At a minimum of one star, even a one-star rating keeps a pick. The separate library deletion rule can still remove it later.

## One-star deletion

**Delete library songs I rate one star** in **Settings > My Library** starts off. The web, desktop and Android apps have the same switch. It works independently of Discovery and ratings from other apps.

While it is on, a rating sync can permanently delete files, including songs you rated one star before you turned it on. A song stays while another listener has it in their favorites or a regular playlist, or rated it above one star. Your own favorites are not protected. Turning it off does not bring files back. A rating sync that is already running deletes nothing more once it is off, and nothing while Soulbeet cannot read the setting. Check **Deletion Checks** in **My Library** on the web for protected songs and permission problems. See [what every deletion checks](mcp.md#what-every-deletion-checks).

One star that you give a Discovery pick in Soulbeet deletes nothing while the pick waits. **Keep**, the heart and connected apps take that star away before the song comes into the library. While Navidrome does not answer, the pick stays where it is.

**Stats** shows whether the rule is on. **Manage** opens the switch and changes nothing.

When you rate a library song one star in an app, a notice with **Undo** stays for five seconds if the rule is on, or if the app cannot tell. The rating is saved after that. Undo sends nothing. This also applies offline, because an app without a connection does not know the setting. Settings shows the last answer of the server even while the app would not hear of a change. The notice does not rely on that answer. Other ratings are saved at once. Two things have no Undo: **1★ & Skip** in Android Auto and in the notification, and ratings made in other apps.

A rating that you give now always counts. If it had to wait for a connection for more than 15 seconds, or until the app was started again, it never replaces a newer one: the app asks for the song first. One star is always checked like this, also when you are online. If the song got another rating in the meantime, on another device or in Navidrome, that one stays and the app tells you once which song it was. If the app cannot find out, one star keeps waiting. After an update, one star that an earlier version of the app left waiting is only sent if the rule is off, and the app tells you if it was not sent.
