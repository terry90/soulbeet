# Download backends

A download backend finds files and fetches them. On fresh bundled installs, the owner can enable any supported combination or use local files only. A server with no enabled backends can still import and play local music.

## Available backends

- `slskd`, Soulseek through [bundled or external slskd](configuration.md#soulseek).
- `archive`, the Internet Archive ([archive.md](archive.md)): searches archive.org and downloads in Soulbeet's own engine, with partial files in `PartialDir` and its transfers in the transfer book, so a restart resumes them.
- `ytdlp`, YouTube Music ([ytdlp.md](ytdlp.md)): lossy only. A Python helper runs ytmusicapi and yt-dlp, one child process per call; its queue is in memory, so a restart loses what was not finished, and its staging folders are in `PartialDir`.
- `gdstudio`, NetEase through GD Studio's API ([gdstudio.md](gdstudio.md)): searches and downloads in Soulbeet's own engine under a call budget for the whole install, with partial files in `PartialDir`. Its transfers are kept in memory only: a restart loses the unfinished ones, which reconcile then treats as lost, and the engine clears its partial folder when it starts.
- `airdcpp`, [Direct Connect](direct-connect.md) through a bundled or external AirDC++ Web Client. AirDC++ downloads each file and checks its TTH. The backend records downloads in the transfer book to recover after a restart. It gives up on a file after 5 minutes without a byte.

## Studio search and 1-tap Acquire & Play

The Studio UI exposes enabled backends in two ways:

- **Download options**: the page lists the sources of an album or a song from every enabled backend (`GET /api/backends/enabled`), can be sorted or narrowed to one backend, and names the backends that did not answer. A search that ends as `TimedOut` with nothing found counts as no answer. When no backend answered, the page says so instead of "no results". The ticked songs go to `POST /api/downloads/queue`, and the page then shows what became of each one. **Retry** sends only the songs whose failure advises `same_source_later`, **Choose another source** only the ones that need one, and a song without an answer is looked up with `POST /api/downloads/sent`, which says what the server knows of a file it was sent. Until that answers, the song cannot be sent again. A song that was accepted from one source has no box in the others. A song or an album without a confident source is listed by `GET /api/downloads/waiting` until its search expires. `POST /api/downloads/waiting/sources` returns what the search found, and `POST /api/downloads/waiting/dismiss` takes it off the list. A pick for it is claimed on the server, so of two clients only the first one queues a file. `lib/shared/src/source_pick/` holds these rules for the web, the desktop app and Android.
- **1-tap Acquire & Play fast-path**: the cloud beside a song of the catalog checks the user's Navidrome library first and starts playing immediately if the track is already owned. Otherwise Soulbeet splits enabled backends into a fast tier (`Delivery::LossyOnly` backends when `prefer_fast` is enabled) and an archival tier (`Delivery::AsFound` backends such as Soulseek and Internet Archive), searching the fast tier first so playback starts without waiting on a slow P2P sweep and falling back to the archival tier when no high-confidence match is found. Real-time stages (`Acquiring -> Importing -> Indexing -> Ready`) stream over the user WebSocket for automatic playback handoff. The request says in `play_now` whether somebody waits to hear the song. With `false` ("Download only", and songs added from Share) the file gets the same full check as an automatic download, for its length and for silence, and a file that fails it is fetched from the next source. With `true`, or without the field as older apps send it, only the quick check runs.
- **Check library again**: `POST /api/downloads/check-library` takes the `{job_id, item}` of every song that Navidrome did not list after its import, and starts the wait for those imports again. It needs a signed-in user and only answers for that user's own imports; an unknown job, one of somebody else, or an item its slot no longer holds comes back under `gone`. A second request while a wait runs joins it, and one within 5 seconds after such a wait ended is answered with the rows as they stand. The wait that follows an import does not count here, so the first request always looks. A request names at most 500 songs, more are refused with 400. A wait may ask Navidrome for a scan; it never searches, downloads, imports or touches a file. The updates socket says `checks_library: true` in its `Hello`, so a client never offers it on a server without it. `lib/shared/src/transfers.rs` works out what every client says about a download, from the state and the index of its rows.
- **Quality upgrades** use `fast_acquisitions` to track eligible downloads. The `archival_upgrade_mode` account setting allows automatic FLAC replacements for all eligible songs (`all_lossy`, new accounts), limits them to favorites and kept tracks (`kept_only`), or disables automatic replacements (`off`). See [automatic quality upgrades](discovery.md#automatic-quality-upgrades).

## The contract

A backend implements `DownloadBackend` (`lib/soulbeet/src/traits.rs`). The app relies on this:

- `id()` is the registry id, and the backend is looked up only by it. `id()` and `name()` equal the backend's `BackendMeta` in `lib/shared/src/backends.rs`; a unit test of each backend checks it.
- A search still running after 180 s is given up on: the app calls `stop_search` on it, which ends whatever it still asks of its service.
- Every `DownloadableItem` that `poll_search` returns names `id()` in `backend`, and its `title` is the wanted MusicBrainz title, so failover can pair files of the same track.
- `quality_score` is `(shared::download::format_score(extension, bitrate) + the backend's own terms).min(1.0)`, so every backend's files sit on one scale. A group's score is `soulbeet::matching::score::group_score`, with `group_quality` for its files' quality: a group that mixes lossless and lossy files counts only the lossy ones.
- Files of a `download` call land at `<DOWNLOAD_PATH>/<destination>/<name>`, `name` being one of `shared::download::landing_names(last segment of DownloadableItem::id)` or a `ticks_copy` of it. That is what `resolve_in_destination` reads.
- `download` gets `owner`, the batch owner's user id. It is opaque and only for sharing the backend fairly between users: never log it, never send it anywhere.
- `QueuedDownload::id` is stable and is the id `get_downloads_for` and `get_download` list the transfer under. Each listed row names the item's `source` and `DownloadableItem::id`, and echoes the `download` call's `request`.
- A succeeded transfer stays listed until `cancel_download` with `remove`. `remove` forgets an ended record and never moves or deletes a file in the destination; the backend's own partial files are its own.
- A backend that keeps transfers in memory loses them on restart; `get_download` then answers None, which reconcile treats as a lost transfer. An ended record may be forgotten 7 days after it ended.
- `queue_position` is the transfer's place in the line it waits in before it starts: the source's queue for a peer backend, the backend's own queue otherwise; `Some(0)` once it is not waiting; None when the backend no longer has the transfer, or when the source has given no place yet.
- `source_status` says whether this backend can fetch from the source now. `Blocked` means the backend will not give this source's files.
- `health_check` is called every 10 s per open tab. A backend that calls a third-party service costs it at most one request per minute, so it caches inside the backend, or answers from its own last request to the service when that is recent (the Internet Archive does). slskd is the user's own server and is checked live.
- Failures, their causes and health answers are shown to every user and written to the log, so they never hold a key, a password or a URL with credentials in it.
- An item `download` cannot send gets no answer, and the caller fails it.
- An item `download` answers `Failed` with `RetryAdvice::OtherSource` (its peer is gone, it refused the file) is sent at once from the next source of its track, as a transfer that fails later is; any other advice fails it. So a refusal says whether another source would do.

When slskd reports a lost Soulseek login while queuing a job, Soulbeet pauses that request for up to one minute in total. It checks `GET application` until slskd is connected and logged in, then retries the interrupted batch with its original ID. Concurrent jobs share the check. If slskd cannot report its login state, the usual retry limit still applies. Songs already accepted stay in the queue. After a longer outage, **Retry** in **Download options** resends only songs that can be tried again from the same source.

A backend whose meta says `Delivery::LossyOnly` is a last resort, by its meta and never by its id:

- auto-download searches it only when no group of the other backends would be picked (a score of `AUTO_SELECT_SCORE_THRESHOLD` or more), and lists its groups after every other group;
- one of its groups is picked without the user only when the user's `lossy_fallback` setting is `auto`; with `never` it is not searched at all;
- each of its batches gets `DuplicateRule::Skip` (`DuplicateRule::for_delivery`), whatever started it, so beets skips what the library has and no lossy file replaces a copy.

Failure texts the app writes for a backend name its `BackendMeta::service` ("Download never appeared in slskd"). A backend's own errors implement `BackendFault`. A file whose bytes do not match the checksum its source gave fails with `transfer_checksum_mismatch`; a full disk with `download_disk_full` and the user action `free_disk_space`.

## Shared pieces

- `soulbeet::partial`: `PartialDir::open(download_path, instance, backend)` is `<DOWNLOAD_PATH>/.soulful-partial/<instance>/<backend>/`, the instance being `services::instance_id()`. Two installs sharing one downloads folder have different instance ids. The first open takes a lock that another server on the same database and downloads folder cannot get. The lock covers one (database, downloads folder) pair: two servers on one database are not supported, whatever their downloads folders.
- A backend writes a partial file only through `PartialDir::open_part(transfer_id, resume)`. `part(transfer_id)` is its path, for reading its length or checksum. `open_part` refuses a part that already landed (a landing cut between its link and its removal) with `AlreadyExists`; the backend then calls `land` again, which only removes the part. Close the file before `land`, and never write through a handle opened before it.
- `partial::land` moves a finished part to its landing name and never replaces a file. It returns once the link and the part's removal are on disk, so the backend may then record the file landed.
- `soulbeet::polite::HostGate::of(base_url)`: the pace and the hold every client of one host shares. A backend that sends its own requests to a host its searches also use waits on it (`wait_for_turn`) and holds it on a 429 or 503 (`hold`), so a rate limit seen by one request holds them all.
- `soulbeet::tags`: `write_tags` replaces a file's tags (FLAC, MP3, Ogg Opus). It runs on a part before `land`, and refuses a file with more than one link. The MusicBrainz ids go in only when the match facts given with them make a close match (title and album scores of 0.8 or more, a known length within 3 s).
- `soulbeet::matching`: path, title, length and version matching, and `assign_tracks`, which gives each wanted track the best file no other track took.
- `soulbeet::TransferBook`: records a backend keeps across restarts, in the `backend_transfers` table (`services::transfer_book()`).
- `soulbeet::process::ProcessGroup`: a child process in a process group of its own, killed as a whole when the guard drops. beets and the YouTube Music helper run in one, so a cancel, a timeout or a turn-off ends every process they started.

## Building a backend

`init_download_backend` builds a backend's handle for the registry. A handle is built again whenever the registry drops it: when an admin turns the backend on, when its own settings are saved, and after any lookup error. The backend's process-wide engine (its workers, its queue, its running transfers) outlives those rebuilds. So:

- Resume, prune and `clear_except` run once, when the engine is first created, never on a rebuild of the handle. A rebuild while transfers run must not touch their parts or their book entries.
- An engine that keeps partial files opens its `PartialDir` before anything else. On any error (another server holds the lock, the downloads folder cannot be written) the backend reports it as its health failure and touches neither the book nor any file.
- A build holds up the lookups of its own id only, so keep it short and never look the same backend up from inside it.
- The Internet Archive engine (`soulbeet::archive::ENGINE`) is the model, and the YouTube Music (`soulbeet::ytdlp::ENGINE`) and GD Studio (`soulbeet::gdstudio::ENGINE`) ones follow it: the build starts it once and wraps each handle around it; the handle keeps the generation it was built in, and the engine's stop bumps the generation, so an older handle's `download` and `start_search` fail with `backend_not_configured`. When the backend is turned off before anything built it since a restart, its stop arm still forgets the unfinished transfers the previous run left in the book, and deletes their partial files. GD Studio keeps no book, so its arm deletes every partial file the previous run left.

## Where a backend plugs in

Each of these takes one block per backend:

- `lib/shared/src/backends.rs`: the backend's `BackendMeta` const and its entry in `ALL`.
- `lib/shared/src/lib.rs` and `lib/soulbeet/src/lib.rs`: `pub mod <id>;`.
- `lib/shared/src/failure.rs`: its `Service` variant and the wire test entry. `api/src/core/mod.rs::logged` names each `Service` too.
- `api/src/services.rs`: its id in `downloaders`, its arm in `init_download_backend`, and its arm in `stop_backend`.
- `web/src/views/source_setup.rs` for the first owner's source choices. Only offer a source when the running image and stack support it.
- `ui/src/components/settings/backends.rs`: an `extra_settings` arm, only for a backend with a settings form of its own.
- `e2e/stubs/src/main.ts` (import and listen), `e2e/compose.e2e.yml` (env in both app services, port).
- `docs/configuration.md` (a subsection under "Download sources") and `docs/mcp.md` (its `Service` line).

## Turning a backend off

The switch is the `app_config` key `<id>_enabled`. Only `"true"` enables a source with a saved value. A missing key defaults to off except for Soulseek, where it preserves the original behavior of existing installs. Fresh bundled setup writes `slskd_enabled=false` before the first sign-in. Read the effective choice through `services::turned_on`, even for Soulseek.

Administrators can change optional sources through `set_backend_enabled`. Bundled Soulseek and Direct Connect use source setup so the connection and sharing settings are applied before the switch changes. Turning a backend off takes three steps.

1. Delete its key or write `"false"` for Soulseek.
2. Drop the built backend (`reload_download_backend(id)`). This waits for a build in flight, so from then on every lookup reads the switch and answers "{name} is turned off in Settings > Connections" (`backend_not_configured`, user action `configure_backend`).
3. Call `stop_backend(id)` to stop all searches and unfinished transfers, delete their partial files and remove their transfer book entries. Entries of finished transfers stay. A handle taken before the drop is refused `download` and `start_search` from then on, until the backend is built again.

Batches still on it then fail through the monitor's lookup with that text. Finished files and their records stay. Turning a backend on writes the key and drops the built backend, so the next lookup builds it. Saving the slskd settings drops only slskd.
