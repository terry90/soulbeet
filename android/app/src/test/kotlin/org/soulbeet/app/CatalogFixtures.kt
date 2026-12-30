package org.soulbeet.app

import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiOnItsWay
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiStanding
import org.soulbeet.core.FfiTransferAction
import org.soulbeet.core.FfiTransferDetails
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferSection
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiWaiting

internal fun catalogSong(title: String, artist: String = "Static Harbor", album: String = "Driftwood Codes") =
    FfiOnlineTrackMatch(
        id = title, mbid = "", releaseMbid = null, title = title, artist = artist, artistId = "artist",
        album = album, albumId = "album", durationSecs = 214u, year = 2019u, coverUrl = null,
        variantLabel = null, provider = MUSICBRAINZ, nameKey = nameKey(artist, title),
    )

internal fun catalogAlbum(title: String, artist: String = "Static Harbor") = FfiOnlineAlbumMatch(
    id = "album", title = title, artist = artist, artistId = "artist", releaseDate = "2019-05-10",
    coverUrl = null, mbid = null, releaseTypes = listOf("Album"), trackCount = 3u, provider = MUSICBRAINZ,
    nameKey = nameKey(artist, title), libraryKey = nameKey(artist, title),
)

internal fun catalogArtist(name: String) = FfiOnlineArtistMatch(
    id = "artist", name = name, disambiguation = null, pictureUrl = null, fanCount = null,
    mbid = null, provider = MUSICBRAINZ,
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

/** What the server lists while nobody is sure of a source for [target]. */
internal fun waitingGroup(job: String, target: FfiPickTarget): FfiTransferGroup {
    val (title, artist) = when (target) {
        is FfiPickTarget.Song -> target.title to target.artist
        is FfiPickTarget.Album -> target.title to target.artist
        is FfiPickTarget.Words -> target.text to ""
    }
    return FfiTransferGroup(
        groupId = "waiting:$job", batchId = null, isAlbum = target is FfiPickTarget.Album, title = title, artist = artist,
        section = FfiTransferSection.NEEDS_SOURCE, notes = emptyList(), percent = 0u, items = emptyList(), activeCount = 0u,
        needsAttentionCount = 1u, completedCount = 0u, keptItem = null, importSent = false, lossyService = null,
        removable = emptyList(), ending = null, check = null, main = FfiTransferAction.PICK_SOURCE,
        menu = listOf(FfiTransferAction.TRY_AGAIN, FfiTransferAction.DETAILS, FfiTransferAction.REMOVE_FROM_LIST),
        opensDetails = false,
        details = FfiTransferDetails(
            results = emptyList(), service = null, sources = emptyList(), sizeBytes = 0uL, speedBps = 0.0,
            file = null, keptIn = null, output = null, lastCheck = null, jobId = job,
        ),
        waiting = FfiWaiting(job, target, nameKey(artist, title)),
    )
}
