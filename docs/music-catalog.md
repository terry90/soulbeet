# Music catalog

A server can keep its own copy of the music listings: artists, albums, editions and their tracklists. Searches for new music are then quicker and keep working while online services are down, and albums and artists open from it too. Imports [look songs up in it](beets.md#musicbrainz-lookups) first. What it does not have is looked up on MusicBrainz, one request a second for the whole server. The catalog holds no audio, and searching it asks no download source.

It is off until an administrator installs it, and nothing about it is requested before that.

## What it costs

The catalog of 30 December 2026:

| | |
|---|---|
| Download of a full catalog, four times a year | 4.9 GB |
| Download in the months between | about 60 MB for each month since the full one |
| One copy, between updates | 8.7 GB |
| Albums newer than the full catalog | about 110 MB for each month since then |
| Second copy, during an update and for a week after it | 8.7 GB |
| Album covers of search results | up to 1 GB |
| Kept free | 2 GB |

Plan on **about 21 GB** for all of it. The first installation alone needs about 11 GB free. There are never three copies. Your music, downloads and backups come on top. A download stops before less than 2 GB are free, and album covers take no more space from then on.

A server downloads **about 20 GB a year**: a full catalog of 4.9 GB in January, April, July and October, and in each of the other months a small file with only the albums that are newer than the full one. These small files add less than 1 GB a year. The daily look for a new one takes less than 10 KB.

An album that is new on MusicBrainz is in the catalog of your server one to seven weeks later, depending on the day. What it does not know yet is looked up on MusicBrainz as before.

The download takes about 7 minutes at 100 Mbit/s. Soulbeet then reads the file once from start to end to check it. That took 9 seconds on a PC with an NVMe disk. Expect about a minute on a hard disk, which was not measured. The server used about 100 MB of memory while installing. During an update, searches go on using the installed catalog. Going back and removing take about a second.

### Which disk

Use an SSD if you can. A search reads a few hundred places all over the file, which an SSD does in well under a second. A hard disk was only simulated, by making each jump to another place take as long as on such a disk. With 8 ms for each, the first search for some words took 5 to 8 seconds, and the same search again well under a second. With 14 ms, as on a slow or busy disk, most first searches reached the limit of 8 seconds. MusicBrainz is then asked for what is missing. A search that you type over is stopped, so that it does not hold up the next one.

A slow disk does not keep a catalog from being installed: Soulbeet tries sample searches for up to a minute, and a download whose checksum is right is used also when they take longer.

## Installing

In **Settings > System > Music catalog**, choose **See what it needs**. Soulbeet shows the download size, the space needed, the free space on the disk that holds the catalog, how much the monthly and quarterly downloads are and what later updates need. **Install** starts the download at once. You can leave the page.

If the connection drops, Soulbeet tries again for a few minutes, then within the hour, then less and less often, at least once a day. It goes on where it stopped. After a restart of the server it goes on at once. **Dismiss** gives up and deletes what was downloaded.

The catalog is kept in `catalog` next to the database. To put it on another disk, set [`CATALOG_DIR`](configuration.md#environment-variables) and, in Docker, mount a volume there. Use a local disk, and a folder that Soulbeet has for itself. To move the catalog, stop Soulbeet, move the folder and set `CATALOG_DIR`. The folder can be left out of backups, since the catalog can be downloaded again.

When the disk with the catalog was not connected at the start, searches use online services. Connect it and choose **Check again**, or wait for the daily look. In Docker, restart the container.

Every download is checked against a signature. A new catalog replaces the one in use only after all of it has arrived, its checksum is right and a few sample searches found no mistake in it. SQLite's own check of the whole file runs once, where the catalog is built. A server does not repeat it, as the checksum proves that the file is the same one. That saves 4 to 9 minutes on a server with two cores, and more on a hard disk, since that check reads the file out of order.

## New music between updates

A catalog knows what MusicBrainz had on the day it was built. When you open an artist, the albums from the catalog are there at once. Soulbeet then asks MusicBrainz which albums, EPs and singles of that artist it has beside them, usually with one or two requests, and keeps the answer for a day. If they arrive while you are already looking at the albums, the page offers **Show more** with their number and moves nothing. The next time you open the artist they are in their usual place.

The page never waits for MusicBrainz. If MusicBrainz is busy, the page shows what the catalog has, and Soulbeet leaves it alone for ten minutes before asking again.

For the few artists with more than 1,800 albums in the catalog, such as Bach and Mozart, and for Various Artists, new albums come only with the next catalog.

With a catalog installed, listeners can also hear [previews of songs](configuration.md#song-previews) they do not have. For that the server asks Apple about the songs on screen. **Song previews** below the catalog turns it off.

## Updates and going back

Soulbeet looks for a new catalog once a day while one is installed. It downloads a full one at a random moment within 7 days after it first saw it, and a small one within a day, so that not all servers download at the same time. The panel shows the day. **Update** does not wait. With **Update automatically** off, the panel only tells you that there is a new one.

The panel shows up to which date music is listed. When nothing newer was published for about 100 days, it says that too.

Each small file has all albums since the full catalog and replaces the one before. So a missed month breaks nothing: until the next one, only the newest albums are missing. A server that was off for months downloads the newest full catalog and the newest small file, and nothing in between. A small file works only with its own full catalog, and the next full catalog makes it unnecessary. If a small file does not work, searches go on with the full catalog alone.

If an update fails, searches keep using the installed catalog, the panel says why, and Soulbeet tries again as described above. A catalog that arrived whole but does not work is not tried again until you choose **Update** or a newer one comes.

**Use the version from** switches to the other copy on the disk. It is offered for a week after an update. Then the other copy is deleted. The albums of the months after a full catalog do not come back with it. Automatic updates leave your choice alone until something newer than both is published.

**Remove** deletes everything. Album covers stay, since searches show them without the catalog too.

Soulbeet reads the catalog with plain reads and does not map it into memory. When its disk disappears, a search in the catalog fails and the server keeps running.

### On a small disk

When there is room for the full catalog but not for the small file with the newer albums, Soulbeet installs the full one alone. The panel then says how much is missing for the rest. Soulbeet looks once a day and downloads the small file when there is room.

An update needs room for a second copy next to the one in use. Without it, Soulbeet does not start the update and the panel says how much is missing. You can turn on **Remove the old catalog before an update** instead. Such an update makes sure that every part of the new catalog can be downloaded, deletes the installed one, then downloads the new one. Until that is done, searches use online services, and there is no version to go back to. With this on, Soulbeet still keeps both copies whenever they fit.

### When a catalog is withdrawn

A published catalog can turn out to be wrong. The publisher then lists it as withdrawn, and every server that uses it stops within about a day, also with automatic updates off. When only the small file with newer albums was wrong, the full catalog stays in use without it. Otherwise the server goes back to the other copy on its disk. Without one, searches use online services until a corrected catalog is installed. The panel says what happened. A withdrawn catalog is never installed again, and an older list cannot undo that.

### When Soulbeet is too old

A version of Soulbeet reads catalogs of its own layout and of the one before. Each layout is published at its own address, so an older Soulbeet keeps the last catalog it can read and finds no newer ones. When the panel says that Soulbeet may need an update, the catalog has a layout or a signing key that this version does not know. With a catalog of your own, a wrong `CATALOG_PUBLIC_KEY` says the same.

## Hosting your own

You can build a catalog yourself and serve it from any web server. Building needs about 25 GB of free disk, 11 GB of memory and a few hours, almost all of it the download from MusicBrainz. [Building the catalog](development.md#music-catalog) has the steps.

1. Make a signing key with `catalog-builder keygen --out catalog.key`. It prints the public key and writes the private one to the file, which you keep to yourself.
2. Build, pack and sign the catalog.
3. Serve the folder that `pack` wrote, with `manifest.json`, `manifest.json.sig` and the parts next to each other.
4. On each server, set `CATALOG_MANIFEST_URL` to the address of `manifest.json` and `CATALOG_PUBLIC_KEY` to the public key.

An address with `http://` works on your network, but redirects are followed only to `https://` addresses. To publish an update, pack it under a higher generation: servers take only a catalog newer than the ones they have. Replace `manifest.json` and its signature after the new parts are there, and keep the parts of the catalog before for servers that are still downloading it.

For newer albums without a new full catalog, build a small file from a later export and list it in the same manifest. The parts of the full catalog stay as they are:

```bash
catalog-builder --export export --out additions.db --generation <name> \
  --additions-to published/manifest.json
catalog-builder pack --file additions.db --out pack --generation <name> --source-date <day> \
  --additions-to published/manifest.json
```

`published/manifest.json` is the one you serve now. Upload the new parts from `pack` next to the others, then the signed `manifest.json` and its signature.

To withdraw a catalog, or only the small file, run `catalog-builder withdraw --manifest manifest.json --generation <name>`, sign the manifest again and replace both files. Do the same with the manifest of the next catalog, so that a server that was off meanwhile hears of it too. Packing and withdrawing number the manifest by the clock, and servers refuse one with a lower number than they have seen at this address. Keep the clock of that computer right.

## Where the data comes from

The catalog is built from the core data of [MusicBrainz](https://musicbrainz.org), which is in the public domain under [CC0](https://creativecommons.org/publicdomain/zero/1.0/). The builder reads nothing else: no ratings, tags or editor data, which MusicBrainz publishes under other terms. Album covers are not part of the catalog. Soulbeet asks the [Cover Art Archive](https://coverartarchive.org) for them as they are shown.

## For scripts

An administrator can read `GET /api/system/catalog` and send `POST /api/system/catalog/control` with `{"action": "check"}`, `"install"`, `"cancel"`, `"go_back"`, `"remove"`, `{"action": {"update_itself": false}}` or `{"action": {"replace_first": true}}`.
