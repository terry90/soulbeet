# Music catalog

A server can keep its own copy of the music listings: artists, albums, editions and their tracklists. Searches for new music are then quicker and keep working while online services are down. The catalog holds no audio, and searching it asks no download source.

It is off until an administrator installs it, and nothing about it is requested before that.

## What it costs

The catalog of 30 December 2026:

| | |
|---|---|
| Download | 4.9 GB, at each update |
| On disk | 8.7 GB |
| Free space to install or update | 10.7 GB, of which 2 GB stay free |
| On disk after an update | 17.4 GB, the new catalog and the one before it |
| Memory | The server used 130 MB while installing |

Plan on 20 GB for the catalog folder.

The download takes about 7 minutes at 100 Mbit/s. Soulbeet then checks the file, which is the slow step. During an update, searches go on using the installed catalog. Going back and removing take about a second.

The check was timed on a PC with an AMD Ryzen 9 9950X and an NVMe disk, busy with other work. With Soulbeet held to 2 cores and 2 GB of memory it took 4 to 9 minutes, and without those limits often half a minute. A small home server has slower cores. A hard disk was not measured; the check reads the file out of order, so expect it to take far longer there.

## Installing

In **Settings > System > Music catalog**, choose **See what it needs**. Soulbeet shows the download size, the space needed and the free space on the disk that holds the catalog, then **Install** starts the download. You can leave the page. If the connection drops, the next attempt goes on where the last one stopped. After a restart of the server it goes on by itself.

The catalog is kept in `catalog` next to the database. To put it on another disk, set [`CATALOG_DIR`](configuration.md#environment-variables) and, in Docker, mount a volume there. Use a local disk, and a folder that Soulbeet has for itself.

Every download is checked against a signature. A new catalog replaces the one in use only after all of it has arrived and passed its checks.

## New music between updates

A catalog knows what MusicBrainz had on the day it was built. When you open an artist, the albums from the catalog are there at once. Soulbeet then asks MusicBrainz which albums, EPs and singles of that artist it has beside them, usually with one or two requests, and keeps the answer for a day. If they arrive while you are already looking at the albums, the page offers **Show more** with their number and moves nothing. The next time you open the artist they are in their usual place.

The page never waits for MusicBrainz. If MusicBrainz is busy, the page shows what the catalog has, and Soulbeet leaves it alone for ten minutes before asking again.

For the few artists with more than 1,800 albums in the catalog, such as Bach and Mozart, and for Various Artists, new albums come only with the next catalog.

## Updates and going back

Soulbeet looks for a new catalog once a day and installs it. Each update downloads the whole catalog. Turn off **Update automatically** to decide yourself. If an update fails, searches keep using the installed catalog and the panel says why.

**Use the version from** switches to the other copy on the disk. Automatic updates leave that choice alone until something newer than both is published. That update keeps the copy in use and replaces the other one.

**Remove** deletes both copies.

## Hosting your own

You can build a catalog yourself and serve it from any web server. Building needs about 25 GB of free disk, 11 GB of memory and a few hours, almost all of it the download from MusicBrainz. [Building the catalog](development.md#music-catalog) has the steps.

1. Make a signing key with `catalog-builder keygen --out catalog.key`. It prints the public key and writes the private one to the file, which you keep to yourself.
2. Build, pack and sign the catalog.
3. Serve the folder that `pack` wrote, with `manifest.json`, `manifest.json.sig` and the parts next to each other.
4. On each server, set `CATALOG_MANIFEST_URL` to the address of `manifest.json` and `CATALOG_PUBLIC_KEY` to the public key.

An address with `http://` works on your network, but redirects are followed only to `https://` addresses. To publish an update, pack it under a higher generation: servers take only a catalog newer than the ones they have. Replace `manifest.json` and its signature after the new parts are there, and keep the parts of the catalog before for servers that are still downloading it.

## Where the data comes from

The catalog is built from the core data of [MusicBrainz](https://musicbrainz.org), which is in the public domain under [CC0](https://creativecommons.org/publicdomain/zero/1.0/). The builder reads nothing else: no ratings, tags or editor data, which MusicBrainz publishes under other terms. Album covers are not part of the catalog. Soulbeet asks the [Cover Art Archive](https://coverartarchive.org) for them as they are shown.

The published catalog can be a few weeks old. Its date is shown in **Settings > System > Music catalog**.

## For scripts

An administrator can read `GET /api/system/catalog` and send `POST /api/system/catalog/control` with `{"action": "check"}`, `"install"`, `"cancel"`, `"go_back"`, `"remove"` or `{"action": {"update_itself": false}}`.
