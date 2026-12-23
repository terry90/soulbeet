package org.soulbeet.app

import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiOnItsWay
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiStanding
import org.soulbeet.core.FfiTransferSnapshot

internal fun catalogSong(title: String, artist: String = "Static Harbor", album: String = "Driftwood Codes") =
    FfiOnlineTrackMatch(
        id = title, mbid = "", releaseMbid = null, title = title, artist = artist, artistId = "artist",
        album = album, albumId = "album", durationSecs = 214u, year = 2019u, coverUrl = null,
        variantLabel = null, provider = "deezer", nameKey = nameKey(artist, title),
    )

internal fun catalogAlbum(title: String, artist: String = "Static Harbor") = FfiOnlineAlbumMatch(
    id = "album", title = title, artist = artist, artistId = "artist", releaseDate = "2019-05-10",
    coverUrl = null, mbid = null, releaseTypes = listOf("Album"), trackCount = 3u, provider = "deezer",
    nameKey = nameKey(artist, title), libraryKey = nameKey(artist, title),
)

internal fun catalogArtist(name: String) = FfiOnlineArtistMatch(
    id = "artist", name = name, disambiguation = null, pictureUrl = null, fanCount = 42_500uL,
    mbid = null, provider = "deezer",
)

/** The core makes these. Only that two of them are the same matters here. */
internal fun nameKey(artist: String, title: String) = "$artist\n$title"

/** A list of the transfers, with what the core makes of its rows. */
internal fun transferList(
    lists: UInt = 1u,
    requests: Map<String, FfiStanding> = emptyMap(),
    songs: Map<String, FfiStanding> = emptyMap(),
    albums: Map<String, FfiStanding> = emptyMap(),
) = FfiTransferSnapshot(
    connected = true, freshness = FfiFreshness.LIVE, items = emptyList(), groups = emptyList(), history = emptyList(), activeCount = 0u,
    needsAttentionCount = 0u, lists = lists, onItsWay = FfiOnItsWay(requests, songs, albums),
)
