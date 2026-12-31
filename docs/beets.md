# Beets

This page covers how Soulbeet runs beets: the config file, the import flags, skipped imports, image tiers, library databases and album mode. The plugins each image tier ships are in [beets-plugins.md](beets-plugins.md).

## Beets configuration

Soulbeet uses `beets` to import music. Each image tier ships a ready-to-use config at `/app/beets_config.yaml`, with its `plugins:` line matched to that tier, so `compose.yaml` does not require extracting or mounting a config file.

### Customizing settings with an overlay (recommended)

To override specific settings (such as `paths:`, `match.strong_rec_thresh`, or plugin options) while keeping your image tier's plugins and defaults across Soulbeet upgrades, mount a small YAML file and point `BEETS_CONFIG_OVERLAY` at it:

```yaml
services:
  soulbeet:
    environment:
      - BEETS_CONFIG_OVERLAY=/config/override.yaml
    volumes:
      - ./beets:/config:ro
```

For example, `./beets/override.yaml`:

```yaml
paths:
  default: $albumartist/[$year] $album%aunique{}/$track $title
match:
  strong_rec_thresh: 0.15
```

How `BEETS_CONFIG_OVERLAY` merges with `/app/beets_config.yaml` (or `BEETS_CONFIG`):
-   Nested mappings (`match:`, `musicbrainz:`, `import:`, `replaygain:`, plugin blocks, etc.) are deep-merged, so you only need to write the keys you want to change. Commented-out sections (empty mappings) leave the base section intact.
-   Inside `paths:`, keys that override an existing rule (including `comp` / `comp:true` and `singleton` / `singleton:true`) are updated in place, so overriding `comp:` does not shadow `comp:true disctotal:2..`. New custom path rules are placed ahead of the default rules in the order you write them.
-   Lists and scalar values (including `plugins:` and `pluginpath:`) replace the base value when present in the overlay.
-   Use absolute paths for any filesystem paths inside the overlay (for example `pluginpath:` or `smartplaylist.playlist_dir:`), because the merged config is materialized under `/tmp`.
-   Changes to the overlay file are picked up automatically on the next health check or import without restarting the container. **Settings > System** lists both `Config` and `Overlay` and reports any YAML syntax errors immediately.

### Replacing the entire config (`BEETS_CONFIG`)

Setting `BEETS_CONFIG` to another file **replaces** the shipped `/app/beets_config.yaml` (it does not merge with it). Note that `beets_config.yaml` in the repository root is the pre-build template (`plugins: musicbrainz`); Docker builds template its `plugins:` line from `build/tiers/{light,medium,full}.env`. If you want to replace the entire file, copy the baked config out of the image tag you run (for example `:latest`, `:latest-medium`, or `:latest-full`) first:

```sh
docker create --name sb docker.io/docccccc/soulbeet:latest-full \
  && docker cp sb:/app/beets_config.yaml ./beets/config.yaml \
  && docker rm sb
```

Important notes for custom configs:
-   Which plugins each tier installs is listed in [beets-plugins.md](beets-plugins.md). A plugin in `plugins:` that the tier does not install shows as a warning in Settings.
-   `plugins:` must contain `musicbrainz`. Without a metadata source plugin, Soulbeet marks beets as broken.
-   `include:` is ignored in the file you point `BEETS_CONFIG` (or `BEETS_CONFIG_OVERLAY`) at.
-   `mbtwopass` and `mbenrich` live in `/opt/beets-plugins`. If you replace `pluginpath:`, keep `/opt/beets-plugins` in the list (`pluginpath: [/opt/beets-plugins, /data/beets-plugins]`).
-   `discogs` needs `discogs.user_token`.
-   For multi-source configs (such as MusicBrainz alongside Chroma or Discogs), keep `match.distance_weights.data_source: 0.0` so beets does not penalize non-MusicBrainz candidates purely by source.
-   Soulbeet passes `--log`, which overrides `import.log`, and `--noincremental` and `--noresume`, which override `import.incremental` and `import.resume`.
-   `library:` is not used: Soulbeet passes each music folder's own database with `-l` (see [Library databases](#library-databases)).

Soulbeet runs every import through a small driver, `lib/soulbeet/src/beets/import.py`, with the Python that runs beets. The driver runs beets' own `beet` command line with the flags below and notes the matches beets weighed, so a skipped import can be finished with one of them (see [Skipped imports](#skipped-imports)). It also leaves out of the files the tags beets has no value for (see [Tags with no value](beets-plugins.md#tags-with-no-value)). It supports beets 2.8 to 2.11; with a beets it cannot hook into, Soulbeet marks beets as broken.

Default `beet import` flags used:
-   `-v`: Verbose output. The last lines of it (20 lines, 2 KiB) are shown under "Importer output" in the details of a download that was skipped, failed, or imported with a warning
-   `-c [config]`: The config file
-   `-q`: Quiet mode (no user interaction)
-   `--noincremental`: Import a folder again even if beets saw it before, so "Try matching again" always runs
-   `--noresume`: Ignore beets' saved progress from an interrupted run
-   `-s`: Singleton mode, passed for single-track downloads (omitted for album downloads unless `BEETS_ALBUM_MODE=false`)
-   `-l [library_path]`: The music folder's library database (see [Library databases](#library-databases))
-   `-d [target_path]`: Import to your personal library folder (or the Discovery profile subdirectory for discovery runs).
-   `--log [file]`: Where beets writes its import log

## MusicBrainz lookups

Beets does not ask `musicbrainz.org` itself. Soulbeet starts a small service for it that listens on `127.0.0.1` only, on a free port, and the import driver sends beets' MusicBrainz requests there. The service answers `GET` requests below `/ws/2/` and asks one host: `musicbrainz.org` over HTTPS, or [`MUSICBRAINZ_HOST`](configuration.md#environment-variables). There is nothing to configure, and no port to publish.

MusicBrainz refuses requests (HTTP 503) from everybody when it is busy. The service copes with that better than one import can:

-   All imports and the rest of the server share one pace of about one request per second. What the server itself asks, such as a search or an album page, goes before imports.
-   A refused request is sent again for up to three minutes, after the pause MusicBrainz asks for. A busy MusicBrainz lets requests in only at the start of every two seconds, so each try goes out at another moment of those two seconds. A mirror is asked again right after the pause. The import waits and stays alive. When a request was given up, later ones wait only a few seconds until MusicBrainz answers again. One import waits at most 15 minutes in all, then its lookup counts as failed.
-   Equal requests at the same time are sent once, and answers are kept in memory for 30 minutes (32 MiB at most).
-   With the [music catalog](configuration.md#music-catalog) installed, a search is answered from it when it holds a song or album with that name and artist. MusicBrainz is searched when none of them fits the files. The chosen recording or release is still read from MusicBrainz.
-   When MusicBrainz refuses that to the end and the catalog knows the recording or release, the files are tagged from the catalog. Such an import has no label, catalogue number, genres or composer, and its sort names are derived from the names. The server log says `MusicBrainz refused, recording ... is tagged from the music catalog`. Match the files again later to fill in the rest.

The bundled `mbtwopass` plugin also looks up fewer results: most songs need one search and one lookup (see [beets-plugins.md](beets-plugins.md)).

To let beets ask MusicBrainz itself, or a mirror for imports alone, set the host in your beets config or overlay. Then none of the above applies, and beets uses its own retries and rate limit:

```yaml
musicbrainz:
  host: musicbrainz.example.org
  https: yes
```

`host: musicbrainz.org` does the same with the official server. Beets also asks MusicBrainz itself when the service cannot start, which the server log says.

## Skipped imports

In quiet mode, beets skips files it cannot match confidently. Soulbeet keeps the download. For a playlist, open **Activity > Imports** and find the track under **Needs a match** in **Playlist Imports**. You can finish the import there even if the list of **Transfers** has not loaded yet. While the page says **Reconnecting…**, the buttons of this list wait. Every other download is under **Needs a match** in **Transfers**.

Press **Choose match** to compare the recordings or editions beets found, best first. Nothing is chosen for you. Check the year, the version, how many tracks match and what differs, select a match and press **Import selected edition** (**Import selected song** for a single track). Soulbeet applies it (`-S <id>`) even when beets would have skipped it. If the import is refused, the reason is shown under the button and your choice stays.

If none of the matches fits, open **Other ways to import**:

-   **Use a MusicBrainz link** takes the link or ID of a release for an album, or of a recording for a track.
-   **Edit tags** lets you enter the artist, album and year yourself.
-   **Import tracks separately** looks up each track of an album by itself.

What you typed stays when you close the matches or switch between these ways. Only the way whose button you press is used.

An album of which only a part was downloaded usually ends up here. beets finds the right release, and the shipped configuration (`match.max_rec.missing_tracks: low`) still leaves the decision to you whenever tracks are missing. Choose the edition to import the tracks you have as a part of that album. [Album mode](#album-mode-beets_album_mode) shows how to let beets accept incomplete albums by itself.

Open the three dots of the download for other ways to finish it. Its kept folder and the output of beets are under **Details**.

-   **Try matching again** runs beets again on the same download, for example after a configuration change.
-   **Import with current tags** keeps the file’s own tags and skips lookup (`-A`). Each track needs an artist and title, plus an album name in album mode. If tags are missing, open **Choose match** and **Edit tags** to enter them before importing. This check prevents beets from filing unrelated songs under the same empty name and replacing one when `duplicate_action: remove` is enabled.
-   **Cancel album downloads**, in **Transfers**, stops the songs of the album that are still downloading. It is only there while some are.
-   **Discard downloaded files…**, in **Transfers**, lists the files it would delete. Nothing is deleted until you confirm that list. If the files change while you look at it, Soulbeet shows the new list and asks again. Songs already in your library stay. For a playlist track, this skips the track without adding it to the playlist.

**Clear history** under **Completed** only takes finished and cancelled songs off the list. It never deletes music, and imports that still need a match stay where they are.

For a playlist, choosing a download source comes earlier. **Skip** at that stage cancels the search before a file is downloaded.

## After the import

beets moves a finished download into your library folder, and Navidrome then has to notice it. Until it does, **Transfers** says **Adding to library**. A song is **In library** only once Navidrome lists that very file, by its path and its size, never by its title. Each song of an album is looked for by itself, so the ones Navidrome lists are **In library** even when another one is missing. **Already in library** means that the library had the song before the download, so beets left it out. A server that is not connected to Navidrome has nobody to ask, and says **Imported**.

If Navidrome does not list a song after its scan, the download stands under **Needs attention**. Its files are in your library folder and may be the only copy, so nothing there offers to discard them. **Check library again** asks Navidrome once more for the songs it did not list, with a new scan where one is needed. It never searches, downloads, imports or changes a file, and pressing it again while it runs starts nothing. If the song still does not show, look at the library path that Navidrome reads and at the permissions of the file. **Details** says why the last check found nothing, and when that was.

Imports from an earlier Soulbeet version do not say which song each file belongs to. Their songs are still **In library** or missing together, as they were in that version.

Like a failed download, a song that misses is kept by the pages and apps that were open when that happened. A page forgets it when it is loaded again. The desktop app and the Android app keep it when their connection drops or they go offline, until they are closed, you sign out, or they use another server. When the server no longer remembers the import, the row says that it cannot be checked any more.

## Existing library import

Choose **New import** on Home, in Library, under **Activity > Imports** or under **Settings > My Library**. Scan the folder, then check whether the preview describes files in your personal library or copies from an external folder. The server checks the folder path, including any subfolder you enter. If you are not an administrator, choose a subfolder inside an approved import location. It cannot overlap another listener’s library.

For a personal folder, the default is **Leave files untouched**. An external folder only supports **Tag & Organize** and the preview shows that the files will be copied.

-   **Leave files untouched** (`register_as_is`) records the current tags in the beets database without changing the files or looking up new metadata. Automatic quality upgrades skip music imported this way.
-   **Tag & Organize** matches music with MusicBrainz and arranges it by artist and album. Moving files in your personal library can reset Navidrome play counts or ratings, even if beets has never indexed those files.
-   **Tag In-Place** updates tags without moving or renaming files.
-   **Enrich In-Place** (`enrich_in_place`) fills in missing genres, cover art, lyrics and ReplayGain in your personal library without moving, renaming or deleting files. Start it with **Add missing details** in **Settings > My Library** or via MCP.

### Reviewing an import

-   Running an import again skips files already indexed in the folder's beets database. **Enrich In-Place** revisits indexed tracks to fill in missing metadata.
-   **Every client shows the same import.** The website and the desktop app list imports under **Activity > Imports**, Android at the top of **Transfers**. The server does the work, so you can close the app. A restart of the server pauses the import, and **Resume** goes on where it stopped. Android only shows imports that are running or need you.
-   **Songs that need you** appear one at a time, under **Needs a match** or **Failed**. **Choose match** opens the picker with the MusicBrainz releases that come close, a field for a MusicBrainz link or ID, and the current tags. **Try again** repeats the lookup. The number on Activity and Transfers counts these songs together with the downloads that need you.
-   **Remove from list** only takes a song off the list. Its file stays where it is.
-   **Pause** stops after the album or song that is being imported. **Cancel remaining import** ends the import: everything already imported stays, and no file is deleted.

## Image tiers

Compose uses Full (`:latest-full`) by default, including cover art, lyrics and ReplayGain. Medium (`:latest-medium`) includes AcoustID fingerprint matching with the `chroma` plugin. Light (`:latest`) includes MusicBrainz tagging only. See [image tags](beets-plugins.md#image-tags) for release and development builds, tier changes and custom plugins.

## Library databases

Each user's personal music folder in Soulbeet has its own beets library database. beets uses it to find duplicates within that folder, and Soulbeet uses it to forget or move a track of that folder when it is deleted or replaced. One beets database cannot hold several music folders, which is why the `library:` setting of a beets config is not used.

Soulbeet keeps these databases with its own data: in a `beets-libraries` folder next to the database file `DATABASE_URL` names, at each music folder's path. With `DATABASE_URL=sqlite:/data/soulbeet.db`, the library of `/music/Person1` is `/data/beets-libraries/music/Person1/.beets_library.db`.

### Keep the library databases on a local disk

beets stores its library in SQLite, and SQLite cannot lock a file on most network shares (NFS, SMB/CIFS). A library database on a share makes imports fail with "The beets library database is locked". Your music can stay on the share; only the folder mounted at `/data` needs to be on a local disk:

```yaml
volumes:
  - ./data:/data              # local disk: soulbeet.db, secret.key, beets-libraries
  - /mnt/nas/music:/music     # the share
```

Earlier versions kept the database at the root of the music folder (`/music/Person1/.beets_library.db`), so on the share. The first start after the upgrade moves it to `beets-libraries`, with its journal file if it has one; for a folder that is not there at that start, its first import, delete or replace does.

If you mount a music folder at another path later, move its folder under `beets-libraries` to the new path as well. Otherwise Soulbeet starts an empty library for it, and beets no longer sees the tracks already there as duplicates.

If you delete a music folder to start it over, delete its folder under `beets-libraries` too (for `/music/Person1`, `/data/beets-libraries/music/Person1`). Otherwise beets still lists the deleted tracks and skips them as duplicates.

### Tracks whose file is gone

Each Discovery profile folder (`Discovery/Balanced` and the others) has a library of its own too. Soulbeet drops a track from its folder's library when it deletes the file, and from its profile folder's library when a discovery track is removed, expires or is kept. On each start it also drops, from the library of each music folder and of each of its profile folders, the tracks whose file is gone. Only the library entries go: no file is touched. A library some of whose tracks are gone and none of whose tracks has its file there is left as it is, since a share that is not mounted looks the same, and so is a track in a folder Soulbeet cannot read.

### When an import tries again by itself

Two problems pass without your help, so Soulbeet imports the files again by itself:

-   **MusicBrainz does not answer.** It turns everybody away when it is busy. Soulbeet tries again after 1, 5, 15 and 30 minutes, then every hour for a day.
-   **The library database is locked** by another program that has it open, such as a `beet` command you started or a backup tool. Soulbeet tries again after 1, 5 and 15 minutes.

The song is under **Failed** in **Transfers** meanwhile, with "Tries again by itself at" and the time under its name. You can still decide sooner: **Try again**, **Choose match** and **Import with current tags** work at once and replace the next try. Many waiting songs are spread over some minutes, and songs imported with their current tags go ahead of them. The tries go on after a restart where they stopped.

When the last try fails too, the song stays under **Failed** and **Try again** starts over. For a locked database, first close the other program or move the data folder to a local disk.

Some imports have no place in **Transfers** where they could wait. An import of a [folder of music](#reviewing-an-import) tries the songs again that MusicBrainz did not answer for, twice, after 1 and 5 minutes, once all others had their turn. A song you add to your library from Discover stays in Discover, and a song you match again keeps its tags. Try those again later.

### Looking up what was asked for

When you pick a song or an album from the catalog, or a playlist or a connected app asks for one, Soulbeet knows its MusicBrainz ID. beets looks that ID up first and takes it when the files are as close to it as a strong match has to be (`match.strong_rec_thresh`). Otherwise it searches as always, so a wrong file never gets the tags of the song you wanted.

### Interacting with your library

Since each folder has its own database, tracks cannot be compared across libraries. You can still use the `beets` CLI on each library, for example to add tracks outside of Soulbeet and keep them in sync with your library.

To manually interact with a library (list tracks, modify tags, remove items, etc.), point `beet` at the folder's database with `-l` and at the folder itself with `-d`. beets stores each track's path relative to the folder, so without `-d` it looks for the files in the wrong place:

```bash
# List all tracks in a library
beet -l /data/beets-libraries/music/Person1/.beets_library.db -d /music/Person1 ls
```

If using Docker, run these commands inside the container:
```bash
docker exec -it <container_name> beet -l /data/beets-libraries/music/Person1/.beets_library.db -d /music/Person1 ls
```

For more beets commands, see the [beets documentation](https://beets.readthedocs.io/en/stable/reference/cli.html).

## Album mode (`BEETS_ALBUM_MODE`)

By default (`BEETS_ALBUM_MODE=auto`, or unset), Soulbeet picks the import mode automatically for each UI download:

-   **Album downloads** import as albums (without `-s`), matching against a MusicBrainz release, writing album tags (`albumartist`, `mb_albumid`, track numbers), and naming files with your `paths.default` template (for example `$albumartist/$album%aunique{}/$track $title`).
-   **Single-track downloads** import as singletons (with `-s`), matching against a MusicBrainz recording and naming files with `paths.singleton`.

Every batch is saved in its own folder named `<label> [<id>]` under the download path, and album imports run beets on that folder.

You can override the automatic behavior with `BEETS_ALBUM_MODE`:

-   `auto` (default): albums import in album mode, individual tracks import as singletons.
-   `true`: import every UI download batch in album mode, including single-track downloads (for example if you want release-level tags like `albumartist` and `mb_albumid` on single tracks too).
-   `false`: import every UI download as singletons (`-s`), matching the previous default behavior.

**Important for Album Mode:**
Since `beets` is run in quiet mode (`-q`), it will skip any imports that require user intervention (e.g., if the metadata doesn't match confidently). A skipped album that beets read as one album can still be imported with a match you pick or as-is (see [Skipped imports](#skipped-imports)). To ensure partial albums or less popular releases are imported correctly, you **must** configure your config file to be more permissive.

Recommended additions to your config file for Album Mode:

```yaml
import:
  # quiet_fallback: asis # Optional: If no strong match, import with existing tags instead of skipping
  timid: no

match:
  strong_rec_thresh: 0.10  # Lower threshold to accept less confident matches
  max_rec:
    missing_tracks: strong
    unmatched_tracks: strong
  distance_weights:
    missing_tracks: 0.1  # Reduce weight (I think default is 0.9) to penalize less for missing tracks, improving the overall score.
    # unmatched_tracks: 0.2  # Optional: Similar for extra tracks.
```

*Note: Tweaking `strong_rec_thresh` and other matching parameters increases the risk of incorrect tags, but is necessary for fully automated imports of obscure or partial albums.*
