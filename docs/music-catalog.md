# Music catalog

A server can keep its own copy of the music listings: artists, albums, editions and their tracklists. Searches for new music are then quicker and keep working while online services are down, and albums and artists open from it too. What it does not have is looked up on MusicBrainz, one request a second for the whole server. The catalog holds no audio, and searching it asks no download source.

It is off until an administrator installs it, and nothing about it is requested before that.

## What it costs

The catalog of 30 December 2026:

| | |
|---|---|
| Download | 4.9 GB, at each update |
| One copy, between updates | 8.7 GB |
| Second copy, during an update and for a week after it | 8.7 GB |
| Album covers of search results | up to 1 GB |
| Kept free | 2 GB |

Plan on **about 20.5 GB** for all of it. The first installation alone needs 10.7 GB free. There are never three copies. Your music, downloads and backups come on top. A download stops before less than 2 GB are free, and album covers take no more space from then on.

New catalogs come about four times a year, so a server downloads about 20 GB a year for them. The daily look for one takes less than 10 KB.

The download takes about 7 minutes at 100 Mbit/s. Soulbeet then reads the file once from start to end to check it. That took 9 seconds on a PC with an NVMe disk. Expect about a minute on a hard disk, which was not measured. The server used about 100 MB of memory while installing. During an update, searches go on using the installed catalog. Going back and removing take about a second.

## Installing

In **Settings > System > Music catalog**, choose **See what it needs**. Soulbeet shows the download size, the space needed, the free space on the disk that holds the catalog and what later updates need. **Install** starts the download at once. You can leave the page.

If the connection drops, Soulbeet tries again for a few minutes, then within the hour, then less and less often, at least once a day. It goes on where it stopped. After a restart of the server it goes on at once. **Dismiss** gives up and deletes what was downloaded.

The catalog is kept in `catalog` next to the database. To put it on another disk, set [`CATALOG_DIR`](configuration.md#environment-variables) and, in Docker, mount a volume there. Use a local disk, and a folder that Soulbeet has for itself. To move the catalog, stop Soulbeet, move the folder and set `CATALOG_DIR`. The folder can be left out of backups, since the catalog can be downloaded again.

When the disk with the catalog was not connected at the start, searches use online services. Connect it and choose **Check again**, or wait for the daily look. In Docker, restart the container.

Every download is checked against a signature. A new catalog replaces the one in use only after all of it has arrived, its checksum is right and a few sample searches found something. SQLite's own check of the whole file runs once, where the catalog is built. A server does not repeat it, as the checksum proves that the file is the same one. That saves 4 to 9 minutes on a server with two cores, and more on a hard disk, since that check reads the file out of order.

## New music between updates

A catalog knows what MusicBrainz had on the day it was built. When you open an artist, the albums from the catalog are there at once. Soulbeet then asks MusicBrainz which albums, EPs and singles of that artist it has beside them, usually with one or two requests, and keeps the answer for a day. If they arrive while you are already looking at the albums, the page offers **Show more** with their number and moves nothing. The next time you open the artist they are in their usual place.

The page never waits for MusicBrainz. If MusicBrainz is busy, the page shows what the catalog has, and Soulbeet leaves it alone for ten minutes before asking again.

For the few artists with more than 1,800 albums in the catalog, such as Bach and Mozart, and for Various Artists, new albums come only with the next catalog.

## Updates and going back

Soulbeet looks for a new catalog once a day while one is installed. It downloads a new one at a random moment within 7 days after it first saw it, so that not all servers download at the same time. The panel shows the day. **Update** does not wait. With **Update automatically** off, the panel only tells you that there is a new one.

The panel shows how old the listings are. When the newest published catalog is more than about six months old, it says that too.

If an update fails, searches keep using the installed catalog, the panel says why, and Soulbeet tries again as described above. A catalog that arrived whole but does not work is not tried again until you choose **Update** or a newer one comes.

**Use the version from** switches to the other copy on the disk. It is offered for a week after an update. Then the other copy is deleted. Automatic updates leave your choice alone until something newer than both is published.

**Remove** deletes both copies. Album covers stay, since searches show them without the catalog too.

Soulbeet reads the catalog with plain reads and does not map it into memory. When its disk disappears, a search in the catalog fails and the server keeps running.

### On a small disk

An update needs room for a second copy next to the one in use. Without it, Soulbeet does not start the update and the panel says how much is missing. You can turn on **Remove the old catalog before an update** instead. Such an update makes sure that every part of the new catalog can be downloaded, deletes the installed one, then downloads the new one. Until that is done, searches use online services, and there is no version to go back to. With this on, Soulbeet still keeps both copies whenever they fit.

### When a catalog is withdrawn

A published catalog can turn out to be wrong. The publisher then lists it as withdrawn, and every server that uses it stops within about a day, also with automatic updates off. It goes back to the other copy on its disk. Without one, searches use online services until a corrected catalog is installed. The panel says what happened. A withdrawn catalog is never installed again, and an older list cannot undo that.

### When Soulbeet is too old

A version of Soulbeet reads catalogs of its own layout and of the one before. Each layout is published at its own address, so an older Soulbeet keeps the last catalog it can read and finds no newer ones. When the panel says that Soulbeet may need an update, the catalog has a layout or a signing key that this version does not know. With a catalog of your own, a wrong `CATALOG_PUBLIC_KEY` says the same.

## Hosting your own

You can build a catalog yourself and serve it from any web server. Building needs about 25 GB of free disk, 11 GB of memory and a few hours, almost all of it the download from MusicBrainz. [Building the catalog](development.md#music-catalog) has the steps.

1. Make a signing key with `catalog-builder keygen --out catalog.key`. It prints the public key and writes the private one to the file, which you keep to yourself.
2. Build, pack and sign the catalog.
3. Serve the folder that `pack` wrote, with `manifest.json`, `manifest.json.sig` and the parts next to each other.
4. On each server, set `CATALOG_MANIFEST_URL` to the address of `manifest.json` and `CATALOG_PUBLIC_KEY` to the public key.

An address with `http://` works on your network, but redirects are followed only to `https://` addresses. To publish an update, pack it under a higher generation: servers take only a catalog newer than the ones they have. Replace `manifest.json` and its signature after the new parts are there, and keep the parts of the catalog before for servers that are still downloading it.

To withdraw a catalog, run `catalog-builder withdraw --manifest manifest.json --generation <name>`, sign the manifest again and replace both files. Do the same with the manifest of the next catalog, so that a server that was off meanwhile hears of it too. Packing and withdrawing number the manifest by the clock, and servers refuse one with a lower number than they have seen at this address. Keep the clock of that computer right.

## Where the data comes from

The catalog is built from the core data of [MusicBrainz](https://musicbrainz.org), which is in the public domain under [CC0](https://creativecommons.org/publicdomain/zero/1.0/). The builder reads nothing else: no ratings, tags or editor data, which MusicBrainz publishes under other terms. Album covers are not part of the catalog. Soulbeet asks the [Cover Art Archive](https://coverartarchive.org) for them as they are shown.

## For scripts

An administrator can read `GET /api/system/catalog` and send `POST /api/system/catalog/control` with `{"action": "check"}`, `"install"`, `"cancel"`, `"go_back"`, `"remove"`, `{"action": {"update_itself": false}}` or `{"action": {"replace_first": true}}`.
